//! `test/save-key`, `test/name-count` and `test/visible-center`: malformed keys of saved slots, and assertions that read
//! less of the screen or of the access tree than they say.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use quote::ToTokens as _;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, Item, Lit, Macro, Member, Pat, Stmt, Token};

use super::{NAME_COUNT, SAVE_KEY, VISIBLE_CENTER, Words, finding, macro_args, peel};
use crate::report::Finding;
use crate::time_bounds::bound_name;

// --- test/save-key ---

/// The `test/save-key` findings of a file, test code or not.
pub(super) fn save_keys(tree: &syn::File) -> Vec<Finding> {
    let mut keys = SaveKeys { catches: false, findings: Vec::new() };
    keys.visit_file(tree);
    keys.findings
}

struct SaveKeys {
    /// Whether the walk is in the arguments of a call of `catch_unwind` or a helper such as `panics(..)`, which run a
    /// closure that may panic.
    catches: bool,
    findings: Vec<Finding>,
}

/// Whether a function or a macro of this name expects the panic of a closure it takes.
fn expects_panic(name: &str) -> bool {
    name != "panic" && name.split('_').any(|word| word == "unwind" || word.starts_with("panic"))
}

fn call_name(e: &ExprCall) -> Option<String> {
    match &*e.func {
        Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        _ => None,
    }
}

fn is_closure(local: &syn::Local) -> bool {
    matches!(&local.init, Some(init) if matches!(peel(&init.expr), Expr::Closure(_)))
}

/// Whether the statements after a closure's `let` give it to a call that [`expects_panic`] names, and call it nowhere
/// else.
fn only_caught(name: &str, rest: &[Stmt]) -> bool {
    // Two closures between the call and the key, since every level reads the statements again.
    let (caught, called) = closure_uses(name, rest, 2);
    caught && !called
}

/// Whether the statements after a closure's `let` give it to a call that [`expects_panic`] names, and whether they call it
/// elsewhere. A closure that calls it counts by its own uses.
fn closure_uses(name: &str, rest: &[Stmt], depth: usize) -> (bool, bool) {
    struct Uses<'n> {
        name: &'n str,
        depth: usize,
        /// Whether a pattern around the walk gives the name to another value.
        hidden: bool,
        caught: bool,
        called: bool,
    }
    impl Uses<'_> {
        fn bound_by(&self, pat: &Pat) -> bool {
            bound_names(pat).contains(self.name)
        }

        /// Runs a walk in which `hides` or a pattern of the walk itself can hide the name.
        fn scope(&mut self, hides: bool, walk: impl FnOnce(&mut Self)) {
            let outer = self.hidden;
            self.hidden |= hides;
            walk(self);
            self.hidden = outer;
        }

        /// Reads statements up to one that gives the name to another local.
        fn read(&mut self, mut stmts: &[Stmt]) {
            while let Some((stmt, rest)) = stmts.split_first() {
                match stmt {
                    Stmt::Local(local) if is_closure(local) || self.renamed_by(local) => self.wrapper(local, rest),
                    stmt => self.visit_stmt(stmt),
                }
                if matches!(stmt, Stmt::Local(local) if self.bound_by(&local.pat)) {
                    break;
                }
                stmts = rest;
            }
        }

        /// Whether a `let` gives the closure another name, as in `let run = bad;` or `let run = AssertUnwindSafe(bad);`.
        fn renamed_by(&self, local: &syn::Local) -> bool {
            let Some(init) = &local.init else { return false };
            let value = match peel(&init.expr) {
                Expr::Call(c) if c.args.len() == 1 && !call_name(c).is_some_and(|name| expects_panic(&name)) => peel(&c.args[0]),
                value => value,
            };
            !self.hidden && matches!(value, Expr::Path(p) if p.path.is_ident(self.name))
        }

        /// Reads `let run = || bad();`, which calls `bad` where `run` is called, as in `catch_unwind(run)`, or a `let` that
        /// [`Self::renamed_by`] accepts.
        fn wrapper(&mut self, local: &syn::Local, rest: &[Stmt]) {
            let renamed = self.renamed_by(local);
            let called = std::mem::take(&mut self.called);
            self.visit_local(local);
            if (std::mem::replace(&mut self.called, called) || renamed)
                && let (Some(name), Some(depth)) = (bound_name(&local.pat), self.depth.checked_sub(1))
            {
                let (caught, called) = closure_uses(&name, rest, depth);
                self.caught |= caught;
                self.called |= called;
            }
        }
    }
    impl<'ast> Visit<'ast> for Uses<'_> {
        // An item cannot use a local of the function around it.
        fn visit_item(&mut self, _: &'ast Item) {}

        fn visit_block(&mut self, block: &'ast Block) {
            self.read(&block.stmts);
        }

        fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
            let hides = e.inputs.iter().any(|pat| self.bound_by(pat));
            self.scope(hides, |uses| visit::visit_expr_closure(uses, e));
        }

        fn visit_arm(&mut self, arm: &'ast syn::Arm) {
            self.scope(self.bound_by(&arm.pat), |uses| visit::visit_arm(uses, arm));
        }

        fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
            self.visit_expr(&e.expr);
            self.scope(self.bound_by(&e.pat), |uses| uses.visit_block(&e.body));
        }

        fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
            visit::visit_expr_let(self, e);
            self.hidden |= self.bound_by(&e.pat);
        }

        fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
            self.scope(false, |uses| {
                uses.visit_expr(&e.cond);
                uses.visit_block(&e.then_branch);
            });
            if let Some((_, other)) = &e.else_branch {
                self.visit_expr(other);
            }
        }

        fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
            self.scope(false, |uses| visit::visit_expr_while(uses, e));
        }

        fn visit_expr_call(&mut self, e: &'ast ExprCall) {
            if call_name(e).is_some_and(|name| expects_panic(&name)) {
                self.caught |= !self.hidden && Words::of(e.args.to_token_stream()).has(self.name);
                return;
            }
            self.called |= !self.hidden && matches!(peel(&e.func), Expr::Path(p) if p.path.is_ident(self.name));
            visit::visit_expr_call(self, e);
        }

        fn visit_macro(&mut self, mac: &'ast Macro) {
            if mac.path.segments.last().is_some_and(|s| expects_panic(&s.ident.to_string())) {
                self.caught |= !self.hidden && Words::of(mac.tokens.clone()).has(self.name);
                return;
            }
            for arg in macro_args(mac) {
                Uses::visit_expr(self, &arg);
            }
        }
    }
    let mut uses = Uses { name, depth, hidden: false, caught: false, called: false };
    uses.read(rest);
    (uses.caught, uses.called)
}

impl<'ast> Visit<'ast> for SaveKeys {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !f.attrs.iter().any(|a| a.path().is_ident("should_panic")) {
            visit::visit_item_fn(self, f);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let mut stmts = block.stmts.as_slice();
        while let Some((stmt, rest)) = stmts.split_first() {
            // `let bad = || SaveKey::new("place"); assert!(catch_unwind(bad).is_err());`
            let caught = matches!(stmt, Stmt::Local(local)
                if is_closure(local) && bound_name(&local.pat).is_some_and(|name| only_caught(&name, rest)));
            if !caught {
                self.visit_stmt(stmt);
            }
            stmts = rest;
        }
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        if !self.catches {
            visit::visit_expr_closure(self, e);
        }
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Expr::Path(p) = &*e.func {
            let names: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if let [.., ty, new] = names.as_slice()
                && ty == "SaveKey"
                && (new == "new" || new == "named")
                && let Some(Expr::Lit(syn::ExprLit { lit: Lit::Str(key), .. })) = e.args.first().map(peel)
                && !is_save_key(&key.value())
            {
                self.findings.push(finding(
                    SAVE_KEY,
                    key.span(),
                    format!(
                        "`SaveKey::{new}` panics on {:?} when this runs; write `crate_prefix.name`, whose prefix is lowercase \
                         ASCII letters, digits and underscores",
                        key.value()
                    ),
                ));
            }
        }
        let outer = self.catches;
        self.catches |= call_name(e).is_some_and(|name| expects_panic(&name));
        visit::visit_expr_call(self, e);
        self.catches = outer;
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.segments.last().is_some_and(|s| expects_panic(&s.ident.to_string())) {
            return;
        }
        for arg in macro_args(mac) {
            SaveKeys::visit_expr(self, &arg);
        }
    }
}

/// Whether `SaveKey::new` takes the key: `crate_prefix.name`.
fn is_save_key(key: &str) -> bool {
    key.split_once('.').is_some_and(|(prefix, name)| {
        !prefix.is_empty() && !name.is_empty() && prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

// --- the assertions of one function ---

/// What each local in scope was bound to last.
type Locals = HashMap<String, Local>;

#[derive(Clone)]
struct Local {
    init: Rc<Expr>,
    /// Whether the code can give it another value later.
    mutable: bool,
    /// The locals that its value was made from.
    scope: Rc<Locals>,
}

/// A local that keeps the value it was bound to.
fn kept<'l>(locals: &'l Locals, path: &syn::Path) -> Option<&'l Local> {
    locals.get(&path.get_ident()?.to_string()).filter(|local| !local.mutable)
}

/// How many locals and closures an expression is followed through.
const DEPTH: usize = 6;

/// The functions of a file that return how many nodes of an access tree have a name, by name.
pub(super) fn name_counters(tree: &syn::File) -> HashSet<String> {
    #[derive(Default)]
    struct Functions {
        count: HashSet<String>,
        other: HashSet<String>,
    }
    impl<'ast> Visit<'ast> for Functions {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            let mut locals = Locals::new();
            let counts = tail(&f.block, &mut locals).is_some_and(|last| counts_names(last, &locals, &HashSet::new(), DEPTH));
            let names = if counts { &mut self.count } else { &mut self.other };
            names.insert(f.sig.ident.to_string());
            visit::visit_item_fn(self, f);
        }

        // An imported function of the same name can count the nodes of one role.
        fn visit_use_name(&mut self, name: &'ast syn::UseName) {
            self.other.insert(name.ident.to_string());
        }

        fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
            self.other.insert(rename.rename.to_string());
        }
    }
    let mut functions = Functions::default();
    functions.visit_file(tree);
    let Functions { mut count, other } = functions;
    count.retain(|name| !other.contains(name));
    count
}

/// The `test/name-count` and `test/visible-center` findings of one function in test code.
pub(super) fn check(block: &Block, name_counters: &HashSet<String>) -> Vec<Finding> {
    let mut body = Body {
        name_counters,
        locals: Locals::new(),
        findings: Vec::new(),
        centers: Vec::new(),
        conditions: Vec::new(),
        aimed: HashSet::new(),
        only_reads: false,
    };
    body.visit_block(block);
    let Body { mut findings, centers, conditions, aimed, .. } = body;
    for center in centers {
        // An assertion that also places an edge of the rect against the view describes a rect that is cut on purpose.
        let placed = conditions.iter().any(|condition| {
            let overlaps = matches!(&**condition, Expr::MethodCall(m) if m.method == "intersects");
            !overlaps && Reads::of(condition, &center.subject).other && Reads::of(condition, &center.view).any
        });
        if !placed && !aimed.contains(&center.target) {
            findings.push(center.finding);
        }
    }
    findings
}

/// `<view>.contains(<subject>.center())` in an assertion.
struct Center {
    view: String,
    subject: String,
    /// What a click on the subject takes: the subject without its `.rect`.
    target: String,
    finding: Finding,
}

struct Body<'a> {
    name_counters: &'a HashSet<String>,
    locals: Locals,
    findings: Vec<Finding>,
    centers: Vec<Center>,
    /// The conditions that the function asserts, each without its `&&`.
    conditions: Vec<Rc<Expr>>,
    /// The rects whose center the function uses besides asserting or printing it, such as to click there, and the targets it
    /// clicks.
    aimed: HashSet<String>,
    /// Whether the walk is in the operand of an assertion or in a printed value, where a center is used only when a pointer
    /// action takes it.
    only_reads: bool,
}

impl<'ast> Visit<'ast> for Body<'_> {
    // The walk over the file visits nested items.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.locals.clone();
        visit::visit_block(self, block);
        self.locals = outer;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        bind(&mut self.locals, local);
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        let outer = self.locals.clone();
        e.inputs.iter().for_each(|pat| shadow(&mut self.locals, pat));
        visit::visit_expr_closure(self, e);
        self.locals = outer;
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        let outer = self.locals.clone();
        shadow(&mut self.locals, &e.pat);
        self.visit_block(&e.body);
        self.locals = outer;
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        let outer = self.locals.clone();
        shadow(&mut self.locals, &arm.pat);
        visit::visit_arm(self, arm);
        self.locals = outer;
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        let acts = call_name(e).is_some_and(|name| self.aims(&name, e.args.iter()));
        self.walk(self.only_reads && !acts, |body| visit::visit_expr_call(body, e));
    }

    // `if let Some(clip) = ..` binds in the rest of its condition and in its branch.
    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, e);
        shadow(&mut self.locals, &e.pat);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        let outer = self.locals.clone();
        self.visit_expr(&e.cond);
        self.visit_block(&e.then_branch);
        self.locals = outer;
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        let outer = self.locals.clone();
        visit::visit_expr_while(self, e);
        self.locals = outer;
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == "center" && e.args.is_empty() && !self.only_reads {
            self.aimed.insert(target(&e.receiver));
        }
        // `let seen = clip.contains(row.center());` checks the center and does not use it.
        if e.method == "contains"
            && let Some(Expr::MethodCall(center)) = e.args.first().map(peel)
            && center.method == "center"
        {
            self.visit_expr(&e.receiver);
            self.visit_expr(&center.receiver);
            return;
        }
        let acts = self.aims(&e.method.to_string(), e.args.iter());
        self.walk(self.only_reads && !acts, |body| visit::visit_expr_method_call(body, e));
    }

    // `dbg!(row.center());` prints the center, and `click_at(dbg!(row.center()))` also uses it.
    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        let prints = stmt.semi_token.is_some() && stmt.mac.path.segments.last().is_some_and(|s| s.ident == "dbg");
        self.walk(self.only_reads || prints, |body| visit::visit_stmt_macro(body, stmt));
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let name = mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        let args = macro_args(mac);
        match name.as_str() {
            "assert" | "debug_assert" | "prop_assert" => {
                if let Some(condition) = args.first() {
                    let locals = self.locals.clone();
                    self.asserted(condition, &locals, DEPTH);
                    self.walk(true, |body| Body::visit_expr(body, condition));
                }
            }
            "assert_eq" | "debug_assert_eq" | "prop_assert_eq" => {
                if let [left, right, ..] = args.as_slice() {
                    let locals = self.locals.clone();
                    self.equal(left, right, &locals, mac.span());
                    let holds = |side: &Expr| matches!(peel(side), Expr::Lit(syn::ExprLit { lit: Lit::Bool(b), .. }) if b.value);
                    match (holds(left), holds(right)) {
                        (true, false) => self.asserted(right, &locals, DEPTH),
                        (false, true) => self.asserted(left, &locals, DEPTH),
                        _ => self.conditions.push(Rc::new(syn::parse_quote!((#left, #right)))),
                    }
                    self.walk(true, |body| [left, right].into_iter().for_each(|side| Body::visit_expr(body, side)));
                }
            }
            _ => self.walk(self.only_reads || prints(&name), |body| args.iter().for_each(|arg| Body::visit_expr(body, arg))),
        }
    }
}

/// Whether a macro of this name only prints or logs its values. The text of a `format!` can be a command that clicks.
fn prints(name: &str) -> bool {
    let text = ["print", "println", "eprint", "eprintln"];
    let panics = ["panic", "unreachable", "todo", "unimplemented"];
    let logs = ["trace", "debug", "info", "warn", "error", "log"];
    text.contains(&name) || panics.contains(&name) || logs.contains(&name)
}

impl Body<'_> {
    /// Runs a walk with [`Self::only_reads`] set to `only_reads`.
    fn walk(&mut self, only_reads: bool, walk: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.only_reads, only_reads);
        walk(self);
        self.only_reads = outer;
    }

    /// Notes the targets that a call named for a pointer action takes, as in `fixture.click(&row)`, and returns whether the
    /// name is one.
    fn aims<'e>(&mut self, name: &str, args: impl Iterator<Item = &'e Expr>) -> bool {
        let words = ["click", "clicks", "press", "release", "drag", "hover", "move", "moved", "tap", "PointerMoved"];
        // `is_valid_point(row.center())` and `transform_point(row.center())` only read the center.
        let acts = match name.split('_').next() {
            Some("is" | "has") => false,
            Some("point") => true,
            // An assertion can read `hover_fill(&row)`, while `click_at(..)` and `drag_to(..)` act there too.
            _ if self.only_reads => {
                let last = name.split('_').rfind(|word| !matches!(*word, "at" | "to" | "in" | "on" | "by" | "with"));
                last.is_some_and(|word| words.contains(&word))
            }
            _ => name.split('_').any(|word| words.contains(&word)),
        };
        if acts {
            self.aimed.extend(args.map(target));
        }
        acts
    }

    /// Reads one condition that an assertion needs to be true.
    fn asserted(&mut self, condition: &Expr, locals: &Locals, depth: usize) {
        let Some(depth) = depth.checked_sub(1) else { return };
        let condition = peel(condition);
        match condition {
            Expr::Binary(b) if matches!(b.op, BinOp::And(_)) => {
                // A chain of `&&` nests on the left and is no deeper reading.
                self.asserted(&b.left, locals, depth + 1);
                self.asserted(&b.right, locals, depth + 1);
            }
            Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "any" | "all" | "is_some_and") => {
                if let Some(Expr::Closure(closure)) = m.args.first() {
                    let mut locals = locals.clone();
                    closure.inputs.iter().for_each(|pat| shadow(&mut locals, pat));
                    match &*closure.body {
                        Expr::Block(b) => {
                            if let Some(last) = tail(&b.block, &mut locals) {
                                self.asserted(last, &locals, depth);
                            }
                        }
                        body => self.asserted(body, &locals, depth),
                    }
                }
            }
            Expr::Macro(m) if m.mac.path.is_ident("matches") => {
                if let Ok((pat, Some(guard))) = m.mac.parse_body_with(matches_guard) {
                    let mut locals = locals.clone();
                    shadow(&mut locals, &pat);
                    self.asserted(&guard, &locals, depth);
                }
            }
            Expr::Path(p) => {
                if let Some(local) = kept(locals, &p.path) {
                    self.asserted(&local.init, &local.scope, depth);
                }
            }
            _ => {
                if let Expr::Binary(b) = condition
                    && matches!(b.op, BinOp::Eq(_))
                {
                    self.equal(&b.left, &b.right, locals, condition.span());
                }
                self.contains_center(condition, locals);
                self.conditions.push(Rc::new(condition.clone()));
            }
        }
    }

    /// Reports an equality with the number of nodes that have a name. Zero nodes of any role is a full check, and so is
    /// the same number as before.
    fn equal(&mut self, left: &Expr, right: &Expr, locals: &Locals, span: proc_macro2::Span) {
        let counts = |expr: &Expr| counts_names(expr, locals, self.name_counters, DEPTH);
        let expected = match (counts(left), counts(right)) {
            (true, false) => right,
            (false, true) => left,
            _ => return,
        };
        let (expected, _) = resolve(expected, locals);
        let zero = matches!(expected, Expr::Lit(syn::ExprLit { lit: Lit::Int(n), .. }) if n.base10_digits() == "0");
        // A parameter or a constant can be zero.
        if zero || matches!(expected, Expr::Path(_)) {
            return;
        }
        self.findings.push(finding(
            NAME_COUNT,
            span,
            "counts the nodes with a name whatever their role, and one row or button can put its name on several nodes; take \
             the nodes of one role, as in `by_role(Role::TREE_ITEM)`, and compare their names with the expected list"
                .to_owned(),
        ));
    }

    fn contains_center(&mut self, condition: &Expr, locals: &Locals) {
        let Expr::MethodCall(contains) = condition else { return };
        let (true, Some(Expr::MethodCall(center))) = (contains.method == "contains" && contains.args.len() == 1, contains.args.first().map(peel))
        else {
            return;
        };
        let (view, subject) = (peel(&contains.receiver), peel(&center.receiver));
        if center.method != "center" || !center.args.is_empty() || !is_view(view, locals) || names_a_view(subject) {
            return;
        }
        self.centers.push(Center {
            view: text(view),
            subject: text(subject),
            target: target(subject),
            finding: finding(
                VISIBLE_CENTER,
                contains.method.span(),
                "holds while half of the rect is cut off; use `contains_rect` to check that all of it is visible".to_owned(),
            ),
        });
    }
}

/// The pattern and the guard of `matches!(value, pattern if guard)`.
fn matches_guard(input: ParseStream<'_>) -> syn::Result<(Pat, Option<Expr>)> {
    input.parse::<Expr>()?;
    input.parse::<Token![,]>()?;
    let pat = Pat::parse_multi_with_leading_vert(input)?;
    let guard = if input.peek(Token![if]) {
        input.parse::<Token![if]>()?;
        Some(input.parse()?)
    } else {
        None
    };
    input.parse::<Option<Token![,]>>()?;
    Ok((pat, guard))
}

// --- locals ---

fn bind(locals: &mut Locals, local: &syn::Local) {
    let scope = Rc::new(locals.clone());
    shadow(locals, &local.pat);
    if let (Some(name), Some(init)) = (bound_name(&local.pat), &local.init) {
        let mut pat = &local.pat;
        while let Pat::Type(typed) = pat {
            pat = &typed.pat;
        }
        let mutable = matches!(pat, Pat::Ident(p) if p.mutability.is_some());
        locals.insert(name, Local { init: Rc::new((*init.expr).clone()), mutable, scope });
    }
}

/// The names that a pattern binds.
pub(super) fn bound_names(pat: &Pat) -> HashSet<String> {
    struct Names(HashSet<String>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0.insert(p.ident.to_string());
            visit::visit_pat_ident(self, p);
        }
    }
    let mut names = Names(HashSet::new());
    names.visit_pat(pat);
    names.0
}

/// Forgets the locals whose names a pattern binds.
fn shadow(locals: &mut Locals, pat: &Pat) {
    for name in bound_names(pat) {
        locals.remove(&name);
    }
}

/// The value of a block, with the block's own locals added to `locals`.
fn tail<'b>(block: &'b Block, locals: &mut Locals) -> Option<&'b Expr> {
    for stmt in &block.stmts {
        if let Stmt::Local(local) = stmt {
            bind(locals, local);
        }
    }
    match block.stmts.last() {
        Some(Stmt::Expr(last, None)) => Some(last),
        _ => None,
    }
}

/// What a local was bound to, or the expression itself, with the locals that it reads.
fn resolve<'e>(expr: &'e Expr, locals: &'e Locals) -> (&'e Expr, &'e Locals) {
    let mut at = (peel(expr), locals);
    while let (Expr::Path(p), locals) = at
        && let Some(local) = kept(locals, &p.path)
    {
        at = (peel(&local.init), &*local.scope);
    }
    at
}

fn text(expr: &Expr) -> String {
    expr.to_token_stream().to_string()
}

fn target(expr: &Expr) -> String {
    match peel(expr) {
        Expr::Field(f) if matches!(&f.member, Member::Named(name) if name == "rect") => text(peel(&f.base)),
        expr => text(expr),
    }
}

// --- test/name-count ---

/// Whether an expression is the number of an access tree's nodes that a condition on the name alone picks:
/// `tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Save")).count()`.
fn counts_names(expr: &Expr, locals: &Locals, counters: &HashSet<String>, depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else { return false };
    match peel(expr) {
        Expr::Path(p) => kept(locals, &p.path)
            .is_some_and(|local| !matches!(*local.init, Expr::Closure(_)) && counts_names(&local.init, &local.scope, counters, depth)),
        Expr::Call(c) => {
            let Expr::Path(p) = &*c.func else { return false };
            let Some(name) = p.path.get_ident().map(ToString::to_string) else { return false };
            let Some(local) = locals.get(&name) else { return counters.contains(&name) };
            let (false, Expr::Closure(closure)) = (local.mutable, &*local.init) else { return false };
            let mut locals = (*local.scope).clone();
            closure.inputs.iter().for_each(|pat| shadow(&mut locals, pat));
            match &*closure.body {
                Expr::Block(b) => tail(&b.block, &mut locals).is_some_and(|last| counts_names(last, &locals, counters, depth)),
                body => counts_names(body, &locals, counters, depth),
            }
        }
        Expr::MethodCall(m) if m.method == "count" && m.args.is_empty() => picks_by_name(&m.receiver, locals),
        Expr::MethodCall(m) if m.method == "len" && m.args.is_empty() => {
            let (list, locals) = resolve(&m.receiver, locals);
            matches!(list, Expr::MethodCall(m) if m.method == "collect" && picks_by_name(&m.receiver, locals))
        }
        _ => false,
    }
}

/// Whether an iterator gives the nodes of an access tree that one condition on the name picks. Any other step, such as a
/// second `filter`, can pick the nodes of one role.
fn picks_by_name(expr: &Expr, locals: &Locals) -> bool {
    let (mut at, mut locals) = resolve(expr, locals);
    let mut steps = Vec::new();
    // Keys of the tree have their names in the tree, and the nodes of its update have labels.
    let name = loop {
        match at {
            Expr::MethodCall(m) => match (m.method.to_string().as_str(), m.args.first()) {
                ("into_iter" | "iter" | "copied" | "cloned", None) => {}
                (step @ ("filter" | "filter_map"), Some(Expr::Closure(closure))) => steps.push((step == "filter", closure)),
                ("keys", None) => break "name_of",
                _ => return false,
            },
            // `tree.update().nodes`
            Expr::Field(f) if matches!(&f.member, Member::Named(name) if name == "nodes") => {
                if matches!(resolve(&f.base, locals).0, Expr::MethodCall(m) if m.method == "update" && m.args.is_empty()) {
                    break "label";
                }
                return false;
            }
            _ => return false,
        }
        let Expr::MethodCall(m) = at else { return false };
        (at, locals) = resolve(&m.receiver, locals);
    };
    // The steps from the last one: `filter(name == ..)`, or `filter_map(name)` with a `filter` on the names after it.
    match steps.as_slice() {
        [(true, condition)] => {
            let node = condition.inputs.iter().flat_map(bound_names).collect();
            compares_name(peel(&condition.body), name, &node)
        }
        [(true, _), (false, read)] => reads_name(&read.body, name),
        _ => false,
    }
}

/// Whether a condition on a node looks at its name alone. `node` has the names that the filter's closure gives the node.
fn compares_name(condition: &Expr, name: &str, node: &HashSet<String>) -> bool {
    match condition {
        Expr::Binary(b) if matches!(b.op, BinOp::Eq(_)) => reads_name(&b.left, name) || reads_name(&b.right, name),
        Expr::MethodCall(m) if m.method == "is_some_and" => {
            let Some(Expr::Closure(c)) = m.args.first() else { return false };
            // `|node| node == "Save"` gives the node's name to the label.
            let label: HashSet<String> = c.inputs.iter().flat_map(bound_names).collect();
            one_condition(&c.body, &(node - &label)) && reads_name(&m.receiver, name)
        }
        _ => false,
    }
}

/// Whether the body of a closure that takes a node's name puts one condition on it. An `&&` in its result adds another,
/// and so does reading the node: `|name| { let label = node.role() == Role::LABEL; label && name == "Set" }`.
fn one_condition(body: &Expr, node: &HashSet<String>) -> bool {
    let mut result = peel(body);
    while let Expr::Block(b) = result
        && let Some(Stmt::Expr(last, None)) = b.block.stmts.last()
    {
        result = peel(last);
    }
    !matches!(result, Expr::Binary(b) if matches!(b.op, BinOp::And(_))) && Words::of(body.to_token_stream()).idents.is_disjoint(node)
}

/// Whether an expression is a node's name, read with the method `name`: `tree.name_of(key)` or `node.label()`.
fn reads_name(expr: &Expr, name: &str) -> bool {
    match peel(expr) {
        Expr::MethodCall(m) if m.method == name => m.args.len() == usize::from(name == "name_of"),
        Expr::MethodCall(m) if m.method == "as_deref" => reads_name(&m.receiver, name),
        _ => false,
    }
}

// --- test/visible-center ---

/// Whether an expression is the part of the screen that shows something, by its name: `clip`, `clip_rect`, `viewport`,
/// `fixture.shown()`. A local that a test looks up by a label or a role is a control, such as a clip of a timeline, and
/// so is one looked up by a key, except for the key of a view, as in `keyed(&fixture, "mixer.scroll")`.
fn is_view(expr: &Expr, locals: &Locals) -> bool {
    /// Finds a lookup such as `by_role(..)`, and a string other than an `expect` message and the key of a view.
    struct LookedUp(bool);
    impl<'ast> Visit<'ast> for LookedUp {
        fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
            if e.method == "expect" {
                self.visit_expr(&e.receiver);
            } else {
                visit::visit_expr_method_call(self, e);
            }
        }

        fn visit_lit_str(&mut self, key: &'ast syn::LitStr) {
            self.0 |= !matches!(key.value().rsplit('.').next(), Some("scroll" | "view" | "viewport"));
        }

        fn visit_ident(&mut self, ident: &'ast syn::Ident) {
            self.0 |= ident == "target" || ident.to_string().starts_with("by_");
        }
    }
    let looked_up = |init: &Expr| {
        let mut looked_up = LookedUp(false);
        looked_up.visit_expr(init);
        looked_up.0
    };
    let mut root = expr;
    loop {
        root = match root {
            Expr::MethodCall(m) => peel(&m.receiver),
            Expr::Field(f) => peel(&f.base),
            _ => break,
        };
    }
    let init = match root {
        Expr::Path(p) => p.path.get_ident().and_then(|name| locals.get(&name.to_string())),
        _ => None,
    };
    // `run.clip` is what clips `run`, however the test found the run.
    let own = matches!(expr, Expr::Path(_)) || matches!(expr, Expr::MethodCall(m) if !m.args.is_empty());
    names_a_view(expr) && !looked_up(expr) && !(own && init.is_some_and(|local| looked_up(&local.init)))
}

fn names_a_view(expr: &Expr) -> bool {
    let name = match expr {
        Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Expr::Field(f) => match &f.member {
            Member::Named(name) => Some(name.to_string()),
            Member::Unnamed(_) => None,
        },
        Expr::MethodCall(m) if m.args.is_empty() => Some(m.method.to_string()),
        Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "expand" | "expand2" | "shrink" | "shrink2" | "intersect" | "translate") => {
            return names_a_view(peel(&m.receiver));
        }
        Expr::Call(c) if c.args.is_empty() => return names_a_view(&c.func),
        _ => None,
    };
    let name = name.unwrap_or_default().to_lowercase();
    let last = name.split('_').rfind(|word| !matches!(*word, "rect" | "bounds" | "area"));
    matches!(last, Some("clip" | "viewport" | "view" | "visible" | "shown"))
}

/// How an expression reads another one, given as text.
struct Reads<'s> {
    subject: &'s str,
    any: bool,
    /// Whether it reads anything but `.center()` of it.
    other: bool,
}

impl<'s> Reads<'s> {
    fn of(expr: &Expr, subject: &'s str) -> Self {
        let mut reads = Self { subject, any: false, other: false };
        reads.visit_expr(expr);
        reads
    }
}

impl<'ast> Visit<'ast> for Reads<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::MethodCall(m) = expr
            && m.method == "center"
            && text(peel(&m.receiver)) == self.subject
        {
            self.any = true;
        } else if text(expr) == self.subject {
            self.any = true;
            self.other = true;
        } else {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in macro_args(mac) {
            Reads::visit_expr(self, &arg);
        }
    }
}
