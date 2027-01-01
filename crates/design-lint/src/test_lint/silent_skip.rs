//! `test/silent-skip`: a test that leaves checks out for what the machine has or lacks, and prints no line about it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use proc_macro2::{LineColumn, Span, TokenStream, TokenTree};
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprAssign, ExprAsync, ExprBinary, ExprBreak, ExprCall, ExprClosure, ExprContinue, ExprForLoop, ExprIf,
    ExprLet, ExprLoop, ExprMatch, ExprMethodCall, ExprReturn, ExprTry, ExprWhile, FieldValue, Ident, Item, Label, Lifetime, Lit, LitStr, Local,
    Macro, Member, Pat, Stmt, UnOp,
};

use super::outcomes::operands;
use super::shipped::bound_names;
use super::{Asserting, Body, FileScan, SILENT_SKIP, Words, crate_of, evaluated_macro_args, finding, is_kit, peel};
use crate::report::Finding;
use crate::time_bounds::expr_attrs;

/// A function of test code, as the rule reads it.
pub(super) struct Function<'a> {
    pub(super) block: &'a Block,
    /// The patterns of the function's parameters.
    pub(super) parameters: Vec<&'a Pat>,
    pub(super) is_test: bool,
    /// The type of the `impl` block around it.
    pub(super) owner: Option<&'a str>,
    /// The names in its body, as [`Body`] writes them.
    pub(super) calls: &'a HashSet<String>,
    /// The variables that its file gives a child process, as [`given`] finds them.
    pub(super) given: &'a HashSet<String>,
    /// What its file imports, as `module::name`, by the name that it has in the file.
    pub(super) imported: &'a HashMap<String, String>,
}

/// What the rule reads of a function or a macro of test code, for the calls of it.
#[derive(Clone, Default)]
pub(super) struct Facts {
    /// Whether it prints that a test skips something.
    says: bool,
    /// Whether it asserts something itself. An `unwrap` is no check of the code under test.
    checks: bool,
    /// The names of its variables, as [`variables`] finds them.
    variables: HashSet<String>,
    /// What decides the value that it returns.
    result: Outcome,
}

/// What decides a value.
#[derive(Clone, Default)]
struct Outcome {
    /// Whether the machine decides it.
    asks: bool,
    /// Whether what the machine is able to do decides it: see [`Asked::Ability`].
    ability: bool,
    /// The functions whose results are part of it, as [`called`] writes them.
    calls: HashSet<String>,
}

/// What a call asks the machine for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// To start a program, to make a link, or for the user's rights. The answer says nothing about the data of a test.
    Ability,
    /// A variable, a file, a socket or an adapter.
    Other,
}

/// A place where a function leaves checks out, before the functions of other files are known.
pub(super) struct End {
    finding: Finding,
    causes: Vec<Cause>,
}

/// A condition of a place, when this function neither prints a line for it nor checks anything after it.
struct Cause {
    /// Whether the function asks the machine itself.
    asks: bool,
    /// The functions whose results decide the condition.
    asked_by: HashSet<String>,
    /// What the condition and the values of its locals do.
    condition: Spoken,
    /// What the statements between the condition and the place do.
    since: Spoken,
    /// What the code does that the condition leaves out.
    left: Spoken,
    /// What the code does that runs even when a `return` or a `continue` leaves checks out. `None` for a part.
    kept: Option<Spoken>,
}

// --- what one function does ---

impl Facts {
    /// The facts of a macro, whose body is no Rust code.
    pub(super) fn of_macro(tokens: TokenStream) -> Self {
        let words = Words::of(tokens);
        Self { says: words.strings.iter().any(|text| says_skip(text)), checks: words.idents.iter().any(|name| is_check(name)), ..Self::default() }
    }
}

impl Function<'_> {
    /// What a call of the function says and asks, and the places where it leaves checks out.
    pub(super) fn read(&self) -> (Facts, Vec<End>) {
        let mut spoken = Spoken::default();
        spoken.visit_block(self.block);
        let variables = variables(&self.parameters, self.block);
        let mut places = Places::default();
        places.visit_block(self.block);
        let mut locals = Locals::default();
        locals.visit_block(self.block);
        let code = Code {
            locals: locals.found,
            conditions: locals.conditions,
            variables: &variables,
            given: self.given,
            imported: self.imported,
            owner: self.owner,
            runs_programs: self.calls.iter().any(|call| call == "Command" || call.starts_with("Command::")),
            fails: self.is_test,
        };
        let result = code.result(self.block, &places.gives);
        let checks = spoken.ever(&|part| part.checks);
        let ends = places.found.iter().filter_map(|place| self.end(place, &code, checks)).collect();
        (Facts { says: spoken.ever(&|part| part.says), checks, variables, result }, ends)
    }

    /// The place when the machine can decide it and nothing in this function tells about it. `asserts` is whether the
    /// function checks something itself.
    fn end(&self, place: &Place<'_>, code: &Code<'_, '_>, asserts: bool) -> Option<End> {
        if !self.is_test && !(asserts && place.kind == Kind::Return) {
            return None;
        }
        let needs_return = passes_only_by_return(self.block);
        let reasons = place.reasons.iter().filter(|reason| match place.kind {
            // A helper often returns early when all is well, as after a program that worked. When something is missing, the
            // test that calls it goes on without its checks.
            Kind::Return => reason.condition.missing || self.is_test && !needs_return,
            // A test that passes only by a `return` does not pass without the code that ends in one.
            Kind::Continue | Kind::Part => !needs_return || !matches!(reason.left.last(), Some(Stmt::Expr(Expr::Return(_), _))),
        });
        let causes: Vec<Cause> = reasons.filter_map(|reason| code.cause(reason, place.kind)).collect();
        if causes.is_empty() {
            return None;
        }
        let message = match place.kind {
            Kind::Part => {
                "this part of the test does not run when the machine lacks something, and nothing says so; print a line in an `else`, such \
                 as `eprintln!(\"SKIPPED: mkfifo does not run\")`"
            }
            _ if self.is_test => {
                "this test leaves checks out here for what the machine has or lacks and prints nothing, so a run only says that it passed; \
                 name what is missing first, with `craft_testkit::skip::skip(..)` or `eprintln!(\"SKIPPED: ..\")`"
            }
            _ => {
                "this helper returns before its checks when the machine lacks something and prints nothing, so the test that calls it only \
                 says that it passed; name what is missing first, with `craft_testkit::skip::skip(..)` or `eprintln!(\"SKIPPED: ..\")`"
            }
        };
        Some(End { finding: finding(SILENT_SKIP, place.span, message.to_owned()), causes })
    }
}

/// Whether a test passes only when it comes to a `return`, as one that waits for a file and panics at its end does. Such a
/// test ends in a failure or in a `loop` that no `break` leaves.
fn passes_only_by_return(block: &Block) -> bool {
    match block.stmts.last() {
        Some(Stmt::Expr(Expr::Loop(e), _)) => !has_a_break(e),
        Some(Stmt::Expr(Expr::Call(e), None)) => matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Err")),
        _ => ends_in_a_panic(block),
    }
}

/// Whether a `break` leaves this `loop`. One in a loop inside it does so only with the label of this one.
fn has_a_break(e: &ExprLoop) -> bool {
    struct Breaks<'ast> {
        label: Option<&'ast Lifetime>,
        /// How many loops inside this one are around the current node.
        inner: usize,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Breaks<'ast> {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}
        fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

        fn visit_expr(&mut self, expr: &'ast Expr) {
            let inner = usize::from(is_a_loop(expr));
            self.inner += inner;
            visit::visit_expr(self, expr);
            self.inner -= inner;
        }

        fn visit_expr_break(&mut self, e: &'ast ExprBreak) {
            self.found |= if e.label.is_some() { e.label.as_ref() == self.label } else { self.inner == 0 };
            visit::visit_expr_break(self, e);
        }

        fn visit_macro(&mut self, mac: &'ast Macro) {
            self.found |= self.inner == 0 && Words::of(mac.tokens.clone()).has("break");
        }
    }
    let mut breaks = Breaks { label: e.label.as_ref().map(|label| &label.name), inner: 0, found: false };
    breaks.visit_block(&e.body);
    breaks.found
}

fn is_a_loop(expr: &Expr) -> bool {
    matches!(expr, Expr::ForLoop(_) | Expr::While(_) | Expr::Loop(_))
}

/// Whether an expression is a block that a `break` with its label can leave.
fn is_labeled_block(expr: &Expr) -> bool {
    matches!(expr, Expr::Block(e) if e.label.is_some())
}

/// The functions among the names in [`Body::calls`], which also holds methods and variables. A method's name says little
/// about whose method it is.
fn functions(names: HashSet<String>, variables: &HashSet<String>) -> HashSet<String> {
    names.into_iter().filter(|name| !name.starts_with('.') && !variables.contains(name)).collect()
}

/// The names of a function's variables: its parameters, and each local whose name it does not use before the local has a
/// value. In `let tool = tool();`, the name is first that of another function.
fn variables(parameters: &[&Pat], block: &Block) -> HashSet<String> {
    let mut names = Names::default();
    names.visit_block(block);
    let Names { bound, used } = names;
    let locals = bound.into_iter().filter(|(name, from)| used.get(name).is_none_or(|first| first >= from));
    let mut variables: HashSet<String> = locals.map(|(name, _)| name).collect();
    for pat in parameters {
        variables.extend(bound_names(pat).into_iter().map(ToString::to_string));
    }
    variables
}

/// The names in a function.
#[derive(Default)]
struct Names {
    /// Where a local of this name first has a value.
    bound: HashMap<String, LineColumn>,
    /// Where the code first uses this name.
    used: HashMap<String, LineColumn>,
}

impl Names {
    fn bind(&mut self, pat: &Pat, from: LineColumn) {
        bound_names(pat).into_iter().for_each(|name| note(&mut self.bound, name, from));
    }

    /// Notes the names in the arguments of a macro. One after a dot is a field or a method.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut after_dot = false;
        for token in tokens {
            let is_dot = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '.');
            match token {
                TokenTree::Ident(name) if !after_dot => note(&mut self.used, &name, name.span().start()),
                TokenTree::Group(group) => self.tokens(group.stream()),
                _ => {}
            }
            after_dot = is_dot;
        }
    }
}

/// Keeps the first place of a name.
fn note(places: &mut HashMap<String, LineColumn>, name: &syn::Ident, at: LineColumn) {
    places.entry(name.to_string()).and_modify(|first| *first = at.min(*first)).or_insert(at);
}

impl<'ast> Visit<'ast> for Names {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_local(&mut self, local: &'ast Local) {
        self.bind(&local.pat, local.semi_token.span.end());
        visit::visit_local(self, local);
    }

    fn visit_expr_let(&mut self, e: &'ast ExprLet) {
        self.bind(&e.pat, e.expr.span().end());
        visit::visit_expr_let(self, e);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.bind(&e.pat, e.expr.span().end());
        visit::visit_expr_for_loop(self, e);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.bind(&arm.pat, arm.pat.span().start());
        visit::visit_arm(self, arm);
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        e.inputs.iter().for_each(|pat| self.bind(pat, pat.span().start()));
        visit::visit_expr_closure(self, e);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(name) = path.get_ident() {
            note(&mut self.used, name, name.span().start());
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.tokens(mac.tokens.clone());
    }
}

/// The variables of the environment that the file gives a child process with `.env(..)`, with `.envs(..)` or in a field
/// `env` or `envs`: a constant by its name, and a text in quotes. A test that reads one of them runs a part of another test.
pub(super) fn given(tree: &syn::File) -> HashSet<String> {
    let mut given = Given::default();
    given.visit_file(tree);
    given.0
}

#[derive(Default)]
struct Given(HashSet<String>);

impl Given {
    /// Adds the first value of each pair of a list, such as `[(NAME, value)]` or `vec![(NAME.into(), value)]`.
    fn pairs(&mut self, list: &Expr) {
        let name = |pair: &Expr| if let Expr::Tuple(pair) = pair { pair.elems.first().and_then(variable) } else { None };
        match peel(list) {
            Expr::Array(list) => self.0.extend(list.elems.iter().filter_map(name)),
            Expr::Macro(list) => self.0.extend(evaluated_macro_args(&list.mac).iter().filter_map(name)),
            Expr::MethodCall(list) => self.pairs(&list.receiver),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for Given {
    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        match e.args.first() {
            Some(name) if e.method == "env" => self.0.extend(variable(name)),
            Some(pairs) if e.method == "envs" => self.pairs(pairs),
            _ => {}
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        if matches!(&field.member, Member::Named(name) if name == "env" || name == "envs") {
            self.pairs(&field.expr);
        }
        visit::visit_field_value(self, field);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        evaluated_macro_args(mac).iter().for_each(|arg| self.visit_expr(arg));
    }
}

/// The name of a variable of the environment: a constant's, or a text in quotes, also when a method converts it, as in
/// `NAME.into()`. A local can hold any name.
fn variable(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Lit(e) => match &e.lit {
            Lit::Str(name) => Some(format!("\"{}\"", name.value())),
            _ => None,
        },
        Expr::Path(e) => e.path.segments.last().map(|s| s.ident.to_string()).filter(|name| name.starts_with(char::is_uppercase)),
        Expr::MethodCall(e) if e.args.is_empty() => variable(&e.receiver),
        _ => None,
    }
}

/// What some code prints, asserts and names. The branches of each `if` and `match` are kept apart, since only one runs.
#[derive(Default)]
struct Spoken {
    /// Whether it prints that a test skips something.
    says: bool,
    /// Whether it asserts something itself.
    checks: bool,
    /// The functions that it names.
    named: Body,
    choices: Vec<Choice>,
    /// Whether it leaves the code around it with a `return`, a `break` or a `continue`.
    leaves: bool,
    /// Whether the code being read is in a loop or a block with a label. A `break` or a `continue` there need not leave the
    /// code around it.
    in_loop: bool,
    /// Whether that loop or block is in this branch. A loop can run no time, and a `break` can leave a block before the
    /// `return` in it, so such a `return` need not run.
    in_own_loop: bool,
    /// Whether the code being read is in a closure, which a `return` ends and nothing else.
    in_closure: bool,
}

/// The branches of an `if`, a `match` or a `let` with an `else`. One of them runs.
struct Choice {
    /// Where the condition starts.
    at: LineColumn,
    /// What decides each side of an `&&` in the condition. [`Code::decide`] fills it in.
    decided: Vec<Outcome>,
    branches: Vec<Spoken>,
}

impl Spoken {
    /// Whether some part of the code has what `has` looks for.
    fn ever(&self, has: &dyn Fn(&Self) -> bool) -> bool {
        has(self) || self.choices.iter().flat_map(|choice| &choice.branches).any(|branch| branch.ever(has))
    }

    /// Whether the code after this one never runs without what `has` looks for: this one has it itself, or an `if` or a
    /// `match` has it in each branch that does not leave.
    fn always(&self, has: &dyn Fn(&Self) -> bool) -> bool {
        self.chosen(has, &|_| false)
    }

    /// [`Spoken::always`], but one branch is enough where the machine `asks` for the choice: a line in it is about what the
    /// machine has or lacks.
    fn chosen(&self, has: &dyn Fn(&Self) -> bool, asks: &dyn Fn(&Choice) -> bool) -> bool {
        has(self)
            || self.choices.iter().any(|choice| {
                let all = choice.branches.iter().all(|branch| branch.leaves || branch.chosen(has, asks));
                all || asks(choice) && choice.branches.iter().any(|branch| branch.chosen(has, asks))
            })
    }

    /// Reads one branch on its own.
    fn branch(&self, read: impl FnOnce(&mut Self)) -> Self {
        let mut branch = Self { in_loop: self.in_loop, in_closure: self.in_closure, ..Self::default() };
        read(&mut branch);
        branch
    }

    fn choose(&mut self, condition: &Expr, branches: Vec<Self>) {
        self.choices.push(Choice { at: condition.span().start(), decided: Vec::new(), branches });
    }
}

impl<'ast> Visit<'ast> for Spoken {
    // A nested function counts through a call of it.
    fn visit_item(&mut self, item: &'ast Item) {
        self.named.visit_item(item);
    }

    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        self.says |= says_skip(&text.value());
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.checks |= path.segments.last().is_some_and(|s| is_check(&s.ident.to_string()));
        self.named.visit_path(path);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let around = (self.in_loop, self.in_own_loop, self.in_closure);
        self.leaves |= !self.in_closure
            && match expr {
                Expr::Return(_) => !self.in_own_loop,
                Expr::Break(_) | Expr::Continue(_) => !self.in_loop,
                // The code after this loop does not run.
                Expr::Loop(e) => !self.in_loop && !has_a_break(e),
                _ => false,
            };
        let can_end_early = is_a_loop(expr) || is_labeled_block(expr);
        self.in_loop |= can_end_early;
        self.in_own_loop |= can_end_early;
        self.in_closure |= matches!(expr, Expr::Closure(_) | Expr::Async(_));
        visit::visit_expr(self, expr);
        (self.in_loop, self.in_own_loop, self.in_closure) = around;
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.visit_expr(&e.cond);
        let then = self.branch(|branch| branch.visit_block(&e.then_branch));
        let other = self.branch(|branch| {
            if let Some((_, other)) = &e.else_branch {
                branch.visit_expr(other);
            }
        });
        self.choose(&e.cond, vec![then, other]);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let arms = e.arms.iter().map(|arm| self.branch(|branch| branch.visit_arm(arm))).collect();
        self.choose(&e.expr, arms);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let Some(init) = &local.init else { return };
        // A path bound to `_` names a function and calls nothing.
        if matches!(local.pat, Pat::Wild(_)) && matches!(&*init.expr, Expr::Path(_)) {
            return;
        }
        self.visit_expr(&init.expr);
        if let Some((_, other)) = &init.diverge {
            let other = self.branch(|branch| branch.visit_expr(other));
            self.choose(&init.expr, vec![other, Self::default()]);
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        // The code under test has methods named `fail` too, so only one of the helper's own type is a check.
        self.checks |= if e.method == "fail" { is_own(&e.receiver) } else { is_check(&e.method.to_string()) };
        visit::visit_expr_method_call(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.named.visit_macro(mac);
        // A test prints the text of an assertion only when it fails.
        if mac.path.segments.last().is_some_and(|s| is_check(&s.ident.to_string())) {
            self.checks = true;
            return;
        }
        let words = Words::of(mac.tokens.clone());
        self.says |= words.strings.iter().any(|text| says_skip(text));
        self.checks |= words.idents.iter().any(|name| is_check(name));
    }
}

/// Whether a macro or function of this name checks a result.
fn is_check(name: &str) -> bool {
    matches!(name, "panic" | "unreachable" | "todo" | "unimplemented" | "fail") || name.split('_').any(|word| word == "assert")
}

/// Whether an expression is `self` or a field of it.
fn is_own(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Path(e) => e.path.is_ident("self"),
        Expr::Field(e) => is_own(&e.base),
        _ => false,
    }
}

/// Whether `scripts/early-tests.py` takes a printed text as one that says that a test skips something, as `says_skip` there
/// does: with the word `skipped` or `skipping`, or `SKIP` in capitals.
fn says_skip(text: &str) -> bool {
    text.lines().any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        words.iter().enumerate().any(|(at, word)| {
            let plain = word.trim_end_matches(['.', ',', ':', ';']);
            let skips = plain == "SKIP" || plain.eq_ignore_ascii_case("skipped") || plain.eq_ignore_ascii_case("skipping");
            // A number beside the word counts what ran, and the test kits name what a variable forbids.
            let before = at.checked_sub(1).and_then(|at| words.get(at));
            let after = if word.ends_with(':') { None } else { words.get(at + 1) };
            skips
                && !before.is_some_and(|word| is_value(word))
                && !before.into_iter().chain(after).any(|other| *other == "forbids" || is_number(other))
        })
    })
}

fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.')
}

/// Whether a word of a format text prints a value, as `{count}` does. Before `skipped`, such a value is a number. One that is
/// printed with its quotes, as by `{name:?}`, is a text.
fn is_value(word: &str) -> bool {
    word.starts_with('{') && word.trim_end_matches([',', '.']).ends_with('}') && !word.contains('?')
}

// --- where a function leaves checks out ---

/// Where a function leaves checks out.
struct Place<'ast> {
    kind: Kind,
    span: Span,
    /// The conditions around it, or the one of a part.
    reasons: Vec<Reason<'ast>>,
}

/// A condition that can lead to a place.
struct Reason<'ast> {
    condition: Condition<'ast>,
    /// The statements between the condition and the place.
    since: Vec<&'ast Stmt>,
    /// The statement that holds the condition, and the ones that the place can leave out after it, in the order of the code.
    /// The code of a part.
    left: Vec<&'ast Stmt>,
    /// The statements that run whatever the condition is. Empty for a part.
    kept: Vec<&'ast Stmt>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A `return` of nothing.
    Return,
    /// A `continue`, which leaves out a case of several.
    Continue,
    /// An `if` with no `else`.
    Part,
}

#[derive(Clone, Copy)]
struct Condition<'ast> {
    expr: &'ast Expr,
    /// Whether the code behind it runs when something is missing, as the `else` of a `let Some(..)` does.
    missing: bool,
}

/// Reads a function for its places. The `return` of a closure or a nested function ends no test.
#[derive(Default)]
struct Places<'ast> {
    /// The conditions around the current node, each with the number of statements before its block and the position in `rest`
    /// of the statement that holds it.
    conditions: Vec<(Condition<'ast>, usize, usize)>,
    /// The statements before the current one in the blocks around it.
    before: Vec<&'ast Stmt>,
    /// The current statement and the ones after it in each enclosing block.
    rest: Vec<&'ast [Stmt]>,
    /// The enclosing loops, each with its label and the position of its body in `rest`.
    loops: Vec<(Option<&'ast Lifetime>, usize)>,
    found: Vec<Place<'ast>>,
    /// What the function returns before its end, with the conditions for it: the value of each `return` and each `?`.
    gives: Vec<&'ast Expr>,
}

impl<'ast> Places<'ast> {
    fn visit_loop_body(&mut self, block: &'ast Block, label: Option<&'ast Label>) {
        self.loops.push((label.map(|label| &label.name), self.rest.len()));
        self.visit_block(block);
        self.loops.pop();
    }

    fn under(&mut self, expr: &'ast Expr, missing: bool, read: impl FnOnce(&mut Self)) {
        self.conditions.push((Condition { expr, missing }, self.before.len(), self.rest.len() - 1));
        read(self);
        self.conditions.pop();
    }

    /// Adds a place when a condition is around it. `from` is the position in `rest` of the block that the place ends: the
    /// function's for a `return`, and the loop's for a `continue`.
    fn add(&mut self, kind: Kind, span: Span, from: usize) {
        // The other turns of a loop in that block are left out too, so the whole loop counts.
        let turns = self.loops.iter().map(|&(_, body)| body - 1).find(|&holder| holder >= from);
        let after = |blocks: &[&'ast [Stmt]]| -> Vec<&'ast Stmt> { blocks.iter().rev().flat_map(|&rest| &rest[1..]).collect() };
        // A condition around the loop of a `continue` does not decide which turns end early.
        let inside = self.conditions.iter().filter(|&&(_, _, statement)| statement >= from);
        let reasons: Vec<Reason<'ast>> = inside
            .map(|&(condition, since, statement)| {
                let start = turns.map_or(statement, |holder| holder.min(statement));
                let mut left: Vec<&Stmt> = self.rest[start].iter().collect();
                left.extend(after(&self.rest[from..start]));
                let (before, since) = self.before.split_at(since);
                let mut kept = before.to_vec();
                kept.extend(after(&self.rest[..from]));
                Reason { condition, since: since.to_vec(), left, kept }
            })
            .collect();
        if !reasons.is_empty() {
            self.found.push(Place { kind, span, reasons });
        }
    }
}

impl<'ast> Visit<'ast> for Places<'ast> {
    fn visit_item(&mut self, _: &'ast Item) {}
    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}
    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let size = self.before.len();
        for (at, stmt) in block.stmts.iter().enumerate() {
            self.rest.push(&block.stmts[at..]);
            self.visit_stmt(stmt);
            self.rest.pop();
            self.before.push(stmt);
        }
        self.before.truncate(size);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_pat(&e.pat);
        self.visit_expr(&e.expr);
        self.visit_loop_body(&e.body, e.label.as_ref());
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.visit_expr(&e.cond);
        self.visit_loop_body(&e.body, e.label.as_ref());
    }

    fn visit_expr_loop(&mut self, e: &'ast ExprLoop) {
        self.visit_loop_body(&e.body, e.label.as_ref());
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let Some(init) = &local.init else { return };
        self.visit_expr(&init.expr);
        if let Some((_, other)) = &init.diverge {
            self.under(&init.expr, true, |places| places.visit_expr(other));
        }
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.visit_expr(&e.cond);
        let missing = is_missing(&e.cond);
        // Some checks need root and others a user with fewer rights, so either answer can leave checks out.
        let rights = asks_for_rights(&e.cond);
        self.under(&e.cond, missing || rights, |places| places.visit_block(&e.then_branch));
        if let Some((_, other)) = &e.else_branch {
            self.under(&e.cond, !missing || rights, |places| places.visit_expr(other));
        } else if !missing || rights {
            // Its own condition decides whether the part runs.
            let condition = Condition { expr: &e.cond, missing };
            let reason = Reason { condition, since: Vec::new(), left: e.then_branch.stmts.iter().collect(), kept: Vec::new() };
            self.found.push(Place { kind: Kind::Part, span: e.if_token.span, reasons: vec![reason] });
        }
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        for arm in &e.arms {
            self.under(&e.expr, gives_up(&arm.pat), |places| match &arm.guard {
                Some((_, guard)) => places.under(guard, is_missing(guard), |places| places.visit_expr(&arm.body)),
                None => places.visit_expr(&arm.body),
            });
        }
    }

    fn visit_expr_return(&mut self, e: &'ast ExprReturn) {
        if e.expr.as_deref().is_none_or(is_nothing) {
            self.add(Kind::Return, e.return_token.span, 0);
        }
        self.gives.extend(self.conditions.iter().map(|(condition, _, _)| condition.expr));
        self.gives.extend(e.expr.as_deref());
        visit::visit_expr_return(self, e);
    }

    fn visit_expr_continue(&mut self, e: &'ast ExprContinue) {
        let label = e.label.as_ref();
        if let Some(&(_, from)) = self.loops.iter().rev().find(|&&(name, _)| label.is_none() || name == label) {
            self.add(Kind::Continue, e.continue_token.span, from);
        }
    }

    fn visit_expr_try(&mut self, e: &'ast ExprTry) {
        self.gives.push(&e.expr);
        visit::visit_expr_try(self, e);
    }
}

/// Whether an expression is `()` or `Ok(())`.
fn is_nothing(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Tuple(e) => e.elems.is_empty(),
        Expr::Call(e) => {
            matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Ok")) && e.args.iter().all(is_nothing)
        }
        _ => false,
    }
}

/// Whether a condition holds when something is missing, as `!probe`, `probe.is_none()` and `let Err(e) = probe` do.
fn is_missing(condition: &Expr) -> bool {
    match peel(condition) {
        Expr::Unary(e) => matches!(e.op, UnOp::Not(_)),
        Expr::MethodCall(e) => e.args.is_empty() && (e.method == "is_none" || e.method == "is_err"),
        Expr::Let(e) => gives_up(&e.pat),
        Expr::Binary(e) => is_missing(&e.left) || is_missing(&e.right),
        _ => false,
    }
}

/// Whether a condition asks for the rights of the user, as `geteuid().is_root()` and `getuid() == 0` do.
fn asks_for_rights(condition: &Expr) -> bool {
    match peel(condition) {
        Expr::Unary(e) => asks_for_rights(&e.expr),
        Expr::Binary(e) => asks_for_rights(&e.left) || asks_for_rights(&e.right),
        Expr::MethodCall(e) => e.method == "is_root" || asks_for_rights(&e.receiver),
        Expr::Call(e) => matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "geteuid" || s.ident == "getuid")),
        _ => false,
    }
}

/// Whether a pattern takes the answer of a machine that lacks something: `None`, `Err(_)`, `false` or `_`.
fn gives_up(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) => true,
        Pat::Ident(p) => p.ident == "None",
        Pat::Path(p) => p.path.segments.last().is_some_and(|s| s.ident == "None"),
        Pat::TupleStruct(p) => p.path.segments.last().is_some_and(|s| s.ident == "Err"),
        Pat::Lit(p) => matches!(&p.lit, Lit::Bool(value) if !value.value),
        Pat::Or(p) => p.cases.iter().any(gives_up),
        _ => false,
    }
}

// --- what decides a condition ---

/// A function while its conditions are read.
struct Code<'c, 'ast> {
    /// The values that its locals get, in the order of the code.
    locals: Vec<Bound<'ast>>,
    /// The conditions of its [`Choice`]s, by where they start.
    conditions: HashMap<LineColumn, &'ast Expr>,
    /// The names of its variables, as [`variables`] finds them.
    variables: &'c HashSet<String>,
    given: &'c HashSet<String>,
    imported: &'c HashMap<String, String>,
    owner: Option<&'c str>,
    /// Whether it names `Command`, so that `output()` and `status()` are those of a program.
    runs_programs: bool,
    /// Whether `?` fails the test, as an `unwrap` does.
    fails: bool,
}

/// A local and a value that it gets.
struct Bound<'ast> {
    name: String,
    value: &'ast Expr,
    start: LineColumn,
    end: LineColumn,
    /// The end of the block that the local is in.
    scope: LineColumn,
    /// Whether a `cfg` or a condition can leave the value out, so that the one before it counts too.
    conditional: bool,
}

/// The values that the locals of a function get, and its conditions. An inner value ends before the one around it, so the
/// ends are in order.
#[derive(Default)]
struct Locals<'ast> {
    found: Vec<Bound<'ast>>,
    conditions: HashMap<LineColumn, &'ast Expr>,
    /// The locals that have been declared: the name, the end of the block, and `branches` there.
    declared: Vec<(&'ast Ident, LineColumn, usize)>,
    /// The ends of the blocks around the current node.
    blocks: Vec<LineColumn>,
    /// How many expressions around the current node can leave it out, such as an `if` or a loop.
    branches: usize,
}

impl<'ast> Visit<'ast> for Locals<'ast> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.blocks.push(end_of(block));
        visit::visit_block(self, block);
        self.blocks.pop();
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let condition = match expr {
            Expr::If(e) => Some(&*e.cond),
            Expr::Match(e) => Some(&*e.expr),
            _ => None,
        };
        self.conditions.extend(condition.map(|condition| (condition.span().start(), condition)));
        let branches = usize::from(can_leave_out(expr));
        self.branches += branches;
        visit::visit_expr(self, expr);
        self.branches -= branches;
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        self.visit_expr(&e.left);
        // The value of the left side can leave out the right side of `&&` and of `||`.
        let branches = usize::from(matches!(e.op, BinOp::And(_) | BinOp::Or(_)));
        self.branches += branches;
        self.visit_expr(&e.right);
        self.branches -= branches;
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, other)) = &init.diverge {
                self.conditions.insert(init.expr.span().start(), &init.expr);
                self.branches += 1;
                self.visit_expr(other);
                self.branches -= 1;
            }
        }
        let Some(&scope) = self.blocks.last() else { return };
        let names = bound_names(&local.pat);
        self.declared.extend(names.iter().map(|&name| (name, scope, self.branches)));
        if let Some(init) = &local.init {
            let (start, end, conditional) = (init.eq_token.span.start(), local.semi_token.span.end(), has_cfg(&local.attrs));
            let bound = |name: &Ident| Bound { name: name.to_string(), value: &init.expr, start, end, scope, conditional };
            self.found.extend(names.into_iter().map(bound));
        }
    }

    fn visit_expr_assign(&mut self, e: &'ast ExprAssign) {
        visit::visit_expr_assign(self, e);
        if let Expr::Path(place) = &*e.left
            && let Some(name) = place.path.get_ident()
            && let Some(&outer) = self.blocks.first()
        {
            let (start, end) = (e.eq_token.span.start(), e.right.span().end());
            // A local of an outer block keeps the value after this block. A parameter has no declaration here.
            let declared = self.declared.iter().rev().find(|(declared, scope, _)| *declared == name && start <= *scope);
            let (scope, branches) = declared.map_or((outer, 0), |&(_, scope, branches)| (scope, branches));
            // The attribute of an assignment stands at its left side.
            let conditional = self.branches > branches || has_cfg(&place.attrs);
            self.found.push(Bound { name: name.to_string(), value: &e.right, start, end, scope, conditional });
        }
    }
}

/// Whether some of an expression's code can be left out.
fn can_leave_out(expr: &Expr) -> bool {
    match expr {
        Expr::If(_) | Expr::Match(_) | Expr::Closure(_) | Expr::Async(_) => true,
        _ => is_a_loop(expr) || is_labeled_block(expr) || has_cfg(expr_attrs(expr)),
    }
}

fn has_cfg(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

/// Where a block ends. All of its locals are visible there.
fn end_of(block: &Block) -> LineColumn {
    block.brace_token.span.close().start()
}

impl Code<'_, '_> {
    /// A function as [`called`] writes it, with the name of the type for `Self`.
    fn called(&self, path: &syn::Path) -> String {
        let call = called(path);
        let own = call.strip_prefix("Self::").zip(self.owner).map(|(name, owner)| format!("{owner}::{name}"));
        own.unwrap_or(call)
    }

    fn deciding(&self, before: LineColumn) -> Deciding<'_> {
        Deciding { code: self, before, seen: HashSet::new(), found: Outcome::default(), spoken: Spoken::default() }
    }

    /// What decides the value of the function: its last expression and `gives`, what it returns before.
    fn result(&self, block: &Block, gives: &[&Expr]) -> Outcome {
        let mut deciding = self.deciding(end_of(block));
        deciding.last(block, false);
        for expr in gives {
            deciding.before = expr.span().start();
            deciding.value(expr, false);
        }
        deciding.found
    }

    /// The condition when the machine can decide it and neither it nor the statements since then tell about it.
    fn cause(&self, reason: &Reason<'_>, kind: Kind) -> Option<Cause> {
        let expr = reason.condition.expr;
        let mut deciding = self.deciding(expr.span().start());
        deciding.follow(expr, false);
        let Deciding { found, spoken: mut condition, .. } = deciding;
        // A `continue` and an `if` with no `else` also choose the data of a test, by a file or a variable.
        let (asks, asked_by) = if kind == Kind::Return { (found.asks, found.calls) } else { (found.ability, HashSet::new()) };
        if !asks && asked_by.is_empty() {
            return None;
        }
        let since = self.spoken(&reason.since);
        if since.always(&|part| part.says || part.checks) {
            return None;
        }
        self.resolve(&mut condition);
        self.decide(&mut condition);
        let kept = (kind != Kind::Part).then(|| self.spoken(&reason.kept));
        Some(Cause { asks, asked_by, condition, since, left: self.spoken(&reason.left), kept })
    }

    /// What some of the function's statements print, assert and call.
    fn spoken(&self, stmts: &[&Stmt]) -> Spoken {
        let mut spoken = Spoken::default();
        for stmt in stmts {
            spoken.visit_stmt(stmt);
        }
        self.resolve(&mut spoken);
        spoken
    }

    /// Keeps only the names of functions in each part of the code.
    fn resolve(&self, spoken: &mut Spoken) {
        spoken.named.calls = self.functions(std::mem::take(&mut spoken.named));
        for branch in spoken.choices.iter_mut().flat_map(|choice| &mut choice.branches) {
            self.resolve(branch);
        }
    }

    /// Reads what decides each choice in the code for a condition.
    fn decide(&self, spoken: &mut Spoken) {
        for choice in &mut spoken.choices {
            let sides = self.conditions.get(&choice.at).into_iter().flat_map(|condition| operands(condition, |op| matches!(op, BinOp::And(_))));
            let decided = sides.map(|side| {
                let mut deciding = self.deciding(choice.at);
                deciding.value(side, false);
                deciding.found
            });
            choice.decided = decided.collect();
            choice.branches.iter_mut().for_each(|branch| self.decide(branch));
        }
    }

    /// The functions among the names in some of its code.
    fn functions(&self, mut named: Body) -> HashSet<String> {
        if let Some(owner) = self.owner {
            named.resolve_self(owner);
        }
        functions(named.calls, self.variables)
    }
}

/// Reads what decides an expression.
struct Deciding<'c> {
    code: &'c Code<'c, 'c>,
    /// Where the expression is. A local has the last value that it got before.
    before: LineColumn,
    /// The values of locals that were read, by their place in [`Code::locals`], each also as an asserted one.
    seen: HashSet<(usize, bool)>,
    found: Outcome,
    /// What the expression and the values of its locals print, and the functions that they name.
    spoken: Spoken,
}

impl Deciding<'_> {
    /// Reads an expression, and what it prints and names.
    fn follow(&mut self, expr: &Expr, asserted: bool) {
        self.spoken.visit_expr(expr);
        self.value(expr, asserted);
    }

    /// Adds what decides the value of `expr`. An `asserted` value is one whose failure ends the test, as after `unwrap`.
    fn value(&mut self, expr: &Expr, asserted: bool) {
        match expr {
            Expr::Path(e) => {
                if let Some(name) = e.path.get_ident() {
                    self.local(&name.to_string(), asserted);
                }
            }
            Expr::MethodCall(e) => self.method(e, asserted),
            Expr::Call(e) => self.call(e, asserted),
            Expr::Macro(e) => self.macro_call(&e.mac, asserted),
            Expr::Try(e) => self.value(&e.expr, asserted || self.code.fails),
            Expr::Closure(e) => self.value(&e.body, asserted),
            Expr::Block(e) => self.last(&e.block, asserted),
            Expr::Unsafe(e) => self.last(&e.block, asserted),
            Expr::If(e) => {
                self.value(&e.cond, asserted);
                self.last(&e.then_branch, asserted);
                if let Some((_, other)) = &e.else_branch {
                    self.value(other, asserted);
                }
            }
            Expr::Match(e) => {
                self.value(&e.expr, asserted);
                e.arms.iter().for_each(|arm| self.value(&arm.body, asserted));
            }
            Expr::Binary(e) => {
                self.value(&e.left, asserted);
                self.value(&e.right, asserted);
            }
            Expr::Return(e) => e.expr.iter().for_each(|expr| self.value(expr, asserted)),
            Expr::Tuple(e) => e.elems.iter().for_each(|expr| self.value(expr, asserted)),
            Expr::Array(e) => e.elems.iter().for_each(|expr| self.value(expr, asserted)),
            Expr::Let(e) => self.value(&e.expr, asserted),
            Expr::Field(e) => self.value(&e.base, asserted),
            Expr::Index(e) => self.value(&e.expr, asserted),
            Expr::Unary(e) => self.value(&e.expr, asserted),
            Expr::Reference(e) => self.value(&e.expr, asserted),
            Expr::Paren(e) => self.value(&e.expr, asserted),
            Expr::Group(e) => self.value(&e.expr, asserted),
            Expr::Cast(e) => self.value(&e.expr, asserted),
            Expr::Await(e) => self.value(&e.base, asserted),
            _ => {}
        }
    }

    /// Reads the value of a block: its last expression, or what its last statement returns.
    fn last(&mut self, block: &Block, asserted: bool) {
        let before = std::mem::replace(&mut self.before, end_of(block));
        match block.stmts.last() {
            Some(Stmt::Expr(expr, None) | Stmt::Expr(expr @ Expr::Return(_), _)) => self.value(expr, asserted),
            Some(Stmt::Macro(last)) if last.semi_token.is_none() => self.macro_call(&last.mac, asserted),
            _ => {}
        }
        self.before = before;
    }

    /// Reads the value that a local has here, and the ones before it while the later one can be left out.
    fn local(&mut self, name: &str, asserted: bool) {
        let (code, before) = (self.code, self.before);
        let is_visible = |bound: &Bound<'_>| bound.name == name && bound.end <= before && before <= bound.scope;
        for (at, bound) in code.locals.iter().enumerate().rev().filter(|(_, bound)| is_visible(bound)) {
            if self.seen.insert((at, asserted)) {
                self.before = bound.start;
                self.follow(bound.value, asserted);
                self.before = before;
            }
            if !bound.conditional {
                break;
            }
        }
    }

    fn method(&mut self, e: &ExprMethodCall, asserted: bool) {
        let name = e.method.to_string();
        let alone = e.args.is_empty();
        // How a program ended stays open when it is known to have started.
        if alone && self.code.runs_programs && (name == "success" || name == "code") {
            self.ask(Asked::Ability);
        }
        let asked = match name.as_str() {
            "is_root" => Some(Asked::Ability),
            "output" | "status" | "spawn" | "wait_with_output" if alone && self.code.runs_programs => Some(Asked::Ability),
            "request_adapter" | "request_device" => Some(Asked::Other),
            "open" if opens_a_file(&e.receiver) => Some(Asked::Other),
            name if alone && asks_about_path(name) => Some(Asked::Other),
            _ => None,
        };
        if let Some(asked) = asked.filter(|_| !asserted) {
            self.ask(asked);
            return;
        }
        self.value(&e.receiver, asserted || ends_a_failure(e));
        for arg in &e.args {
            match arg {
                Expr::Closure(_) => self.value(arg, asserted),
                Expr::Path(function) if !asserted && self.is_function(&function.path) => self.function(&function.path),
                _ if matches!(name.as_str(), "or" | "zip" | "and" | "xor" | "chain" | "unwrap_or" | "then_some" | "map_or") => {
                    self.value(arg, asserted)
                }
                _ => {}
            }
        }
    }

    fn call(&mut self, e: &ExprCall, asserted: bool) {
        let Expr::Path(callee) = peel(&e.func) else {
            self.value(&e.func, asserted);
            return;
        };
        let given = callee.path.segments.last().is_some_and(|s| s.ident == "var" || s.ident == "var_os")
            && e.args.first().and_then(variable).is_some_and(|name| self.code.given.contains(&name));
        if asserted || given {
            return;
        }
        if let Some(asked) = asked(&callee.path) {
            self.ask(asked);
            return;
        }
        if self.is_function(&callee.path) {
            self.function(&callee.path);
        } else {
            // A local holds a closure. What a parameter does is up to the caller.
            self.value(&e.func, false);
        }
        for arg in &e.args {
            self.value(arg, false);
            // The callee can call a function that it gets.
            if let Expr::Path(function) = arg
                && self.is_function(&function.path)
            {
                self.function(&function.path);
            }
        }
    }

    fn macro_call(&mut self, mac: &Macro, asserted: bool) {
        // The target decides a `cfg!`, and the report of a run names it.
        if asserted || mac.path.is_ident("cfg") {
            return;
        }
        if mac.path.segments.last().is_some_and(|s| s.ident == "option_env") {
            self.ask(Asked::Other);
            return;
        }
        evaluated_macro_args(mac).iter().for_each(|arg| self.value(arg, false));
    }

    /// Adds a function that the code calls or gives to another one.
    fn function(&mut self, path: &syn::Path) {
        if let Some(asked) = asked(path) {
            self.ask(asked);
            return;
        }
        let call = self.code.called(path);
        // The test kits have a function only under the name of its module.
        self.found.calls.extend(self.code.imported.get(&call).cloned());
        self.found.calls.insert(call);
    }

    fn ask(&mut self, asked: Asked) {
        self.found.asks = true;
        self.found.ability |= asked == Asked::Ability;
    }

    /// Whether a path can name a function, and no variable.
    fn is_function(&self, path: &syn::Path) -> bool {
        path.get_ident().is_none_or(|name| !self.code.variables.contains(&name.to_string()))
    }
}

/// What a call of the function at `path` asks the machine for.
fn asked(path: &syn::Path) -> Option<Asked> {
    let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    let (name, around) = names.split_last()?;
    let owner = around.last().map_or("", String::as_str);
    let socket = matches!(owner, "TcpListener" | "TcpStream" | "UdpSocket" | "UnixListener" | "UnixStream" | "UnixDatagram");
    match name.as_str() {
        "geteuid" | "getuid" | "symlink" | "symlink_file" | "symlink_dir" | "hard_link" => Some(Asked::Ability),
        "var" | "var_os" | "request_adapter" | "request_device" | "enabled_backend_features" => Some(Asked::Other),
        "open" | "create" | "create_new" if owner == "File" => Some(Asked::Other),
        name if owner == "Path" && asks_about_path(name) => Some(Asked::Other),
        name if socket && (name.starts_with("bind") || name.starts_with("connect")) => Some(Asked::Other),
        _ if around.iter().any(|module| module == "fs") => Some(Asked::Other),
        _ => None,
    }
}

/// Whether a method of a path looks at the file system.
fn asks_about_path(name: &str) -> bool {
    matches!(name, "exists" | "try_exists" | "is_file" | "is_dir" | "is_symlink")
}

/// Whether the receiver of an `open` is `OpenOptions` or `File::options()` with its settings.
fn opens_a_file(receiver: &Expr) -> bool {
    match peel(receiver) {
        Expr::MethodCall(e) => opens_a_file(&e.receiver),
        Expr::Call(e) => matches!(&*e.func, Expr::Path(p) if matches!(called(&p.path).as_str(), "OpenOptions::new" | "File::options")),
        _ => false,
    }
}

/// Whether a method ends the test when its receiver is a failure: `unwrap`, `expect`, or `unwrap_or_else(|e| panic!(..))`.
fn ends_a_failure(e: &ExprMethodCall) -> bool {
    match e.method.to_string().as_str() {
        "unwrap" | "expect" | "unwrap_err" | "expect_err" => true,
        "unwrap_or_else" => matches!(e.args.first(), Some(Expr::Closure(closure)) if panics(&closure.body)),
        _ => false,
    }
}

/// Whether an expression is a `panic!` or an `unreachable!`, also as the end of a block.
fn panics(expr: &Expr) -> bool {
    match expr {
        Expr::Macro(e) => is_panic(&e.mac),
        Expr::Block(e) => ends_in_a_panic(&e.block),
        _ => false,
    }
}

fn ends_in_a_panic(block: &Block) -> bool {
    match block.stmts.last() {
        Some(Stmt::Macro(last)) => is_panic(&last.mac),
        Some(Stmt::Expr(last, _)) => panics(last),
        _ => false,
    }
}

fn is_panic(mac: &Macro) -> bool {
    mac.path.segments.last().is_some_and(|s| s.ident == "panic" || s.ident == "unreachable")
}

/// A function as a call names it: `name`, `Type::name` or `module::name`.
fn called(path: &syn::Path) -> String {
    let mut names = path.segments.iter().rev().map(|s| s.ident.to_string());
    let name = names.next().unwrap_or_default();
    match names.next() {
        None => name,
        Some(owner) if matches!(owner.as_str(), "self" | "super" | "crate") => name,
        Some(owner) => format!("{owner}::{name}"),
    }
}

// --- the functions of every file ---

/// Adds the findings of the places that stay silent when the functions of every file are known.
pub(super) fn keep(scans: &mut [FileScan]) {
    let crates: HashSet<PathBuf> = scans.iter().filter(|scan| !scan.ends.is_empty()).map(|scan| crate_of(&scan.path)).collect();
    if crates.is_empty() {
        return;
    }
    let files: Vec<(&Path, &[(String, Body)])> = scans
        .iter()
        .filter(|scan| is_kit(&scan.path) || crates.contains(&crate_of(&scan.path)))
        .map(|scan| (scan.path.as_path(), scan.bodies.as_slice()))
        .collect();
    let having = |holds: fn(&Facts) -> bool, extra| {
        let read = |(name, body): &(String, Body)| {
            let calls = functions(body.calls.clone(), &body.skips.variables);
            (name.clone(), Body { asserts: holds(&body.skips), calls, ..Body::default() })
        };
        Asserting::of(files.iter().map(|(path, bodies)| (*path, bodies.iter().map(read).collect())).chain(extra))
    };
    // Most repositories that run this check do not hold the source of `craft_testkit::skip`, whose functions print the line.
    let prints = |name: &str| (name.to_owned(), Body { asserts: true, ..Body::default() });
    let skip = (Path::new("crates/testkit/src/skip.rs"), vec![prints("skip"), prints("craft_fonts")]);
    let saying = having(|facts| facts.says, Some(skip));
    let known = Known { saying, checking: having(|facts| facts.checks, None), asking: Asking::of(&files) };
    for scan in scans {
        for end in std::mem::take(&mut scan.ends) {
            if end.is_silent(&scan.path, &known) {
                scan.findings.push(end.finding);
            }
        }
    }
}

/// The functions of test code that print the line, that check something, and whose results the machine decides.
/// `saying` and `checking` look a function up by its name alone, as `test/no-assertion` does. A wrong function for a line or
/// for a check that ran only hides a finding.
struct Known {
    saying: Asserting,
    checking: Asserting,
    asking: Asking,
}

impl End {
    /// Whether the machine decides one of the causes, no function prints a line for it, and checks are left out. A `return`
    /// or a `continue` with no check left out also counts when no check runs anyway.
    fn is_silent(&self, path: &Path, known: &Known) -> bool {
        let any = |of: &Asserting, part: &Spoken| part.named.calls.iter().any(|call| of.covers(path, call));
        let says = |part: &Spoken| part.says || any(&known.saying, part);
        let checks = |part: &Spoken| part.checks || any(&known.checking, part);
        let asks = |calls: &HashSet<String>| calls.iter().any(|call| known.asking.covers(path, call));
        let chosen = |choice: &Choice| !choice.decided.is_empty() && choice.decided.iter().all(|side| side.asks || asks(&side.calls));
        self.causes.iter().any(|cause| {
            (cause.asks || asks(&cause.asked_by))
                && (cause.left.ever(&checks) || cause.kept.as_ref().is_some_and(|kept| !kept.always(&checks)))
                && !cause.condition.chosen(&says, &chosen)
                && !cause.since.always(&|part| says(part) || checks(part))
        })
    }
}

/// The functions of test code whose results the machine decides. A wrong one gives a wrong finding, so a call finds a
/// function only in its own file, in the crate's test code, or through the name of the file's module.
#[derive(Default)]
struct Asking {
    /// The functions by name, in each file, in each crate, and below the empty path in the test kits.
    places: HashMap<PathBuf, HashMap<String, Vec<usize>>>,
    /// The file's position in the input and whether the machine decides the function's result.
    asks: Vec<(usize, bool)>,
}

impl Asking {
    fn of(files: &[(&Path, &[(String, Body)])]) -> Self {
        let mut asking = Self::default();
        let mut results = Vec::new();
        for (file, &(path, bodies)) in files.iter().enumerate() {
            let shared = if is_kit(path) { PathBuf::new() } else { crate_of(path) };
            let module = module_of(path);
            for (name, body) in bodies.iter().filter(|(name, _)| !name.starts_with('.')) {
                let places = [(path.to_owned(), name.clone()), (crate_of(path), name.clone()), (shared.clone(), format!("{module}::{name}"))];
                for (place, name) in places {
                    asking.places.entry(place).or_default().entry(name).or_default().push(results.len());
                }
                results.push((path, &body.skips.result));
                asking.asks.push((file, body.skips.result.asks));
            }
        }
        loop {
            let decided = |&at: &usize| !asking.asks[at].1 && results[at].1.calls.iter().any(|call| asking.covers(results[at].0, call));
            let more: Vec<usize> = (0..results.len()).filter(decided).collect();
            if more.is_empty() {
                return asking;
            }
            for at in more {
                asking.asks[at].1 = true;
            }
        }
    }

    /// Whether each file that can provide the call has a function of that name whose result the machine decides.
    fn covers(&self, path: &Path, name: &str) -> bool {
        let found = |place: &Path| self.places.get(place).and_then(|names| names.get(name));
        let functions = found(path).or_else(|| found(&crate_of(path))).or_else(|| found(Path::new("")));
        functions.is_some_and(|functions| {
            let asking: HashSet<usize> = functions.iter().filter_map(|&at| self.asks[at].1.then_some(self.asks[at].0)).collect();
            functions.iter().all(|&at| asking.contains(&self.asks[at].0))
        })
    }
}

/// The name before `::` in a call of a function of this file: its module, or the crate for the root of one.
fn module_of(path: &Path) -> String {
    let text = |part: &OsStr| part.to_string_lossy().into_owned();
    let stem = path.file_stem().map(text).unwrap_or_default();
    match stem.as_str() {
        "mod" => path.parent().and_then(Path::file_name).map(text).unwrap_or_default(),
        "lib" | "main" => format!("craft_{}", path.iter().nth(1).map(text).unwrap_or_default().replace('-', "_")),
        _ => stem,
    }
}
