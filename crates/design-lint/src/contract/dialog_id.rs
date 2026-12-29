//! `contract/dialog-id`: a `Dialog` shown after one that is not always shown has an id of its own.
//!
//! An automatic id is the scope's id joined with the dialog's place among the automatic dialogs shown in that scope in
//! the pass. A dialog behind an `if` takes a place only in the passes that show it, so the next dialog's id changes
//! when it opens or closes, and the state kept under the id goes to the other dialog. A dialog closed through
//! `.opened(..)` keeps its place.
//!
//! The rule counts the dialogs shown before each one and reports it where the count is not the same on every way to it.
//! It reads one function at a time and does not follow calls. Conditions are compared as text: those on one subject with
//! different values are taken to exclude each other, also when the subject is written in between. A dialog whose local
//! gets an id on some way counts as one with an id, a dialog in the guard of a `match` arm counts for that arm alone, a
//! child made from a `Ui` counts as a scope of its own, and the rounds of a loop are not compared.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprAssign, ExprAsync, ExprBinary, ExprBreak, ExprCall, ExprClosure, ExprContinue, ExprForLoop, ExprIf,
    ExprLoop, ExprMatch, ExprMethodCall, ExprPath, ExprReturn, ExprWhile, ImplItemFn, Item, Local, Macro, Pat, PatIdent, TraitItemFn, UnOp,
};

use crate::report::Finding;
use crate::rules::is_test_attr;

use super::Cx;

/// A dialog's automatic id may not depend on whether another dialog is shown.
pub const ID: &str = "contract/dialog-id";

/// The calls that show a container; the first argument is the `Ui`.
const SHOWS: [&str; 5] = ["show", "show_at", "show_at_taking_room", "show_with_tip", "show_at_with_tip"];

/// The macros that do not return.
const PANICS: [&str; 4] = ["panic", "unreachable", "todo", "unimplemented"];

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    if cx.scope.layer(cx.path).is_none() || (!cx.include_tests && cx.file.attrs.iter().any(is_test_attr)) {
        return;
    }
    let mut reader = Reader { include_tests: cx.include_tests, nodes: Vec::new(), names: Vec::new(), bound: 0, shifted: Vec::new() };
    reader.visit_file(cx.file);
    for span in reader.shifted {
        let message = "a `Dialog` shown before this one in the same scope is not always shown, and this one's automatic id changes with it; \
                       give this one an `.id_salt(..)`"
            .to_owned();
        cx.flag_span(out, ID, ID, span, message);
    }
}

/// What a body does, in order, as far as the ids of its dialogs go.
enum Node {
    Show(Shown),
    /// One of the ways is taken.
    Branch(Vec<Way>),
    /// The body of a loop; `fixed` when the number of rounds is written in the source.
    Loop {
        body: Vec<Node>,
        fixed: bool,
    },
    /// Nothing after it in the body runs.
    Jump,
}

/// A dialog with an automatic id is shown.
struct Shown {
    place: Place,
    at: Span,
}

/// What the ordinal of an automatic id is counted under.
#[derive(PartialEq, Eq)]
struct Place {
    /// The `Ui` as written, empty for a local, and the binding its first name refers to.
    ui: String,
    binding: usize,
    /// The type given to `IdSource::AutoFor`; empty for a plain automatic id.
    source: String,
}

struct Way {
    /// What holds when this way is taken.
    facts: Vec<Fact>,
    body: Vec<Node>,
}

/// `subject` has `value`, or has another one.
#[derive(Clone)]
struct Fact {
    subject: String,
    value: String,
    holds: bool,
}

/// A dialog whose id is automatic, before it is shown.
#[derive(Clone)]
struct Automatic {
    source: String,
    at: Span,
}

struct Binding {
    name: String,
    id: usize,
    dialog: Option<Automatic>,
}

/// Reads each function, and each closure on its own, into [`Node`]s and judges them.
struct Reader {
    include_tests: bool,
    nodes: Vec<Node>,
    names: Vec<Binding>,
    bound: usize,
    shifted: Vec<Span>,
}

impl Reader {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.include_tests && attrs.iter().any(is_test_attr)
    }

    /// The nodes that `read` adds.
    fn gather(&mut self, read: impl FnOnce(&mut Self)) -> Vec<Node> {
        let outer = std::mem::take(&mut self.nodes);
        read(self);
        std::mem::replace(&mut self.nodes, outer)
    }

    /// Reads a body that runs on its own.
    fn root(&mut self, read: impl FnOnce(&mut Self)) {
        let body = self.gather(read);
        judge(&body, &mut Vec::new(), &mut Vec::new(), &mut self.shifted);
    }

    /// Reads an item, which sees none of the names around it.
    fn item(&mut self, read: impl FnOnce(&mut Self)) {
        let outer = std::mem::take(&mut self.names);
        self.root(read);
        self.names = outer;
    }

    /// Drops the names bound in `read` after it.
    fn scoped<R>(&mut self, read: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.names.len();
        let out = read(self);
        self.names.truncate(outer);
        out
    }

    fn bind(&mut self, name: String, dialog: Option<Automatic>) {
        self.bound += 1;
        self.names.push(Binding { name, id: self.bound, dialog });
    }

    /// The local that `path` names.
    fn named(&self, path: &ExprPath) -> Option<&Binding> {
        let name = path.path.get_ident()?;
        self.names.iter().rev().find(|binding| name == &binding.name)
    }

    fn branch(&mut self, ways: Vec<Way>) {
        if ways.iter().any(|way| !way.body.is_empty()) {
            self.nodes.push(Node::Branch(ways));
        }
    }

    fn looped(&mut self, body: Vec<Node>, fixed: bool) {
        if !body.is_empty() {
            self.nodes.push(Node::Loop { body, fixed });
        }
    }

    /// The dialog `expr` builds, or holds in a local, when its id is automatic.
    fn automatic(&self, mut expr: &Expr) -> Option<Automatic> {
        let mut source = None;
        let dialog = loop {
            match expr {
                Expr::MethodCall(call) => {
                    let method = call.method.to_string();
                    if SHOWS.contains(&method.as_str()) {
                        return None;
                    }
                    // The last call decides, and the chain is read from its end.
                    if source.is_none() && matches!(method.as_str(), "id" | "id_salt" | "id_source") {
                        source = Some(automatic_source(call)?);
                    }
                    expr = &call.receiver;
                }
                Expr::Paren(inner) => expr = &inner.expr,
                Expr::Call(call) if builds_dialog(call) => break Automatic { source: String::new(), at: call.func.span() },
                Expr::Path(path) => break self.named(path)?.dialog.clone()?,
                _ => return None,
            }
        };
        Some(Automatic { source: source.unwrap_or(dialog.source), at: dialog.at })
    }

    /// The scope of the `Ui` in `expr`, when `expr` is a name or a field.
    fn place(&self, expr: &Expr, source: String) -> Option<Place> {
        let ui = plain(expr);
        let mut root = ui;
        while let Expr::Field(field) = root {
            root = plain(&field.base);
        }
        let Expr::Path(path) = root else { return None };
        path.path.get_ident()?;
        // A reborrow of a `Ui` may have another name, so a local is told by its binding alone.
        let binding = self.named(path).map_or(0, |binding| binding.id);
        let ui = if binding != 0 && matches!(ui, Expr::Path(_)) { String::new() } else { text(ui) };
        Some(Place { ui, binding, source })
    }
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs: &[Attribute] = match item {
            Item::Mod(item) => &item.attrs,
            Item::Fn(item) => &item.attrs,
            Item::Impl(item) => &item.attrs,
            Item::Trait(item) => &item.attrs,
            Item::Const(item) => &item.attrs,
            Item::Static(item) => &item.attrs,
            _ => &[],
        };
        if !self.skipped(attrs) {
            self.item(|reader| visit::visit_item(reader, item));
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        if !self.skipped(&method.attrs) {
            self.item(|reader| visit::visit_impl_item_fn(reader, method));
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        if !self.skipped(&method.attrs) {
            self.item(|reader| visit::visit_trait_item_fn(reader, method));
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        self.scoped(|reader| reader.root(|reader| visit::visit_expr_closure(reader, closure)));
    }

    fn visit_expr_async(&mut self, block: &'ast ExprAsync) {
        self.root(|reader| visit::visit_expr_async(reader, block));
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.scoped(|reader| visit::visit_block(reader, block));
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        self.bind(pat.ident.to_string(), None);
        visit::visit_pat_ident(self, pat);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let Some(init) = &local.init else {
            self.visit_pat(&local.pat);
            return;
        };
        self.visit_expr(&init.expr);
        if let Some((_, other)) = &init.diverge {
            let body = self.gather(|reader| reader.visit_expr(other));
            self.branch(vec![Way { facts: Vec::new(), body }, Way { facts: Vec::new(), body: Vec::new() }]);
        }
        let pat = match &local.pat {
            Pat::Type(typed) => &*typed.pat,
            pat => pat,
        };
        match pat {
            Pat::Ident(name) if name.subpat.is_none() => {
                let dialog = self.automatic(&init.expr);
                let reborrowed = match plain(&init.expr) {
                    Expr::Path(path) => self.named(path).map(|binding| binding.id),
                    _ => None,
                };
                self.bind(name.ident.to_string(), dialog);
                if let (Some(id), Some(binding)) = (reborrowed, self.names.last_mut()) {
                    binding.id = id;
                }
            }
            pat => self.visit_pat(pat),
        }
    }

    /// `dialog = dialog.id_salt(..)`: on some way the dialog has the id, so it counts as one with an id from there on.
    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        visit::visit_expr_assign(self, assign);
        let Expr::Path(path) = &*assign.left else { return };
        let Some(name) = path.path.get_ident() else { return };
        let dialog = self.automatic(&assign.right);
        if let Some(binding) = self.names.iter_mut().rev().find(|binding| name == &binding.name)
            && binding.dialog.is_some()
        {
            binding.dialog = dialog;
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, call);
        if SHOWS.iter().any(|show| call.method == show)
            && let Some(ui) = call.args.first()
            && let Some(dialog) = self.automatic(&call.receiver)
            && let Some(place) = self.place(ui, dialog.source)
        {
            self.nodes.push(Node::Show(Shown { place, at: dialog.at }));
        }
    }

    /// The right side of `&&` and `||` runs on one result of the left side only.
    fn visit_expr_binary(&mut self, binary: &'ast ExprBinary) {
        self.visit_expr(&binary.left);
        let body = self.gather(|reader| reader.visit_expr(&binary.right));
        match binary.op {
            BinOp::And(_) | BinOp::Or(_) => {
                let (then, other) = both_ways(&binary.left);
                let (runs, skips) = if matches!(binary.op, BinOp::And(_)) { (then, other) } else { (other, then) };
                self.branch(vec![Way { facts: runs, body }, Way { facts: skips, body: Vec::new() }]);
            }
            _ => self.nodes.extend(body),
        }
    }

    fn visit_expr_if(&mut self, branch: &'ast ExprIf) {
        self.scoped(|reader| {
            reader.visit_expr(&branch.cond);
            let then = reader.gather(|reader| reader.visit_block(&branch.then_branch));
            let other = reader.gather(|reader| {
                if let Some((_, other)) = &branch.else_branch {
                    reader.visit_expr(other);
                }
            });
            let (holds, fails) = both_ways(&branch.cond);
            reader.branch(vec![Way { facts: holds, body: then }, Way { facts: fails, body: other }]);
        });
    }

    fn visit_expr_match(&mut self, matched: &'ast ExprMatch) {
        self.visit_expr(&matched.expr);
        let subject = subject(&matched.expr);
        let mut ways = Vec::new();
        for arm in &matched.arms {
            let body = self.scoped(|reader| reader.gather(|reader| visit::visit_arm(reader, arm)));
            ways.push(Way { facts: arm_facts(&subject, arm), body });
        }
        self.branch(ways);
    }

    fn visit_expr_for_loop(&mut self, looped: &'ast ExprForLoop) {
        self.visit_expr(&looped.expr);
        self.scoped(|reader| {
            reader.visit_pat(&looped.pat);
            let body = reader.gather(|reader| reader.visit_block(&looped.body));
            reader.looped(body, matches!(plain(&looped.expr), Expr::Array(_)));
        });
    }

    fn visit_expr_while(&mut self, looped: &'ast ExprWhile) {
        self.scoped(|reader| {
            let body = reader.gather(|reader| {
                reader.visit_expr(&looped.cond);
                reader.visit_block(&looped.body);
            });
            reader.looped(body, false);
        });
    }

    fn visit_expr_loop(&mut self, looped: &'ast ExprLoop) {
        let body = self.gather(|reader| reader.visit_block(&looped.body));
        self.looped(body, false);
    }

    fn visit_expr_return(&mut self, jump: &'ast ExprReturn) {
        visit::visit_expr_return(self, jump);
        self.nodes.push(Node::Jump);
    }

    fn visit_expr_break(&mut self, jump: &'ast ExprBreak) {
        visit::visit_expr_break(self, jump);
        self.nodes.push(Node::Jump);
    }

    fn visit_expr_continue(&mut self, _: &'ast ExprContinue) {
        self.nodes.push(Node::Jump);
    }

    fn visit_macro(&mut self, called: &'ast Macro) {
        if called.path.segments.last().is_some_and(|last| PANICS.iter().any(|name| last.ident == name)) {
            self.nodes.push(Node::Jump);
        }
    }
}

/// Whether `call` is `Dialog::new(..)` or `Dialog::prompt(..)`, by any path that ends so.
fn builds_dialog(call: &ExprCall) -> bool {
    let Expr::Path(path) = &*call.func else { return false };
    let mut ends = path.path.segments.iter().rev();
    ends.next().is_some_and(|last| last.ident == "new" || last.ident == "prompt") && ends.next().is_some_and(|owner| owner.ident == "Dialog")
}

/// The [`Place::source`] that a call of an id setter gives, when the id stays automatic: `IdSource::Auto` or
/// `IdSource::AutoFor(..)`, written in the call.
fn automatic_source(call: &ExprMethodCall) -> Option<String> {
    if call.method != "id_source" {
        return None;
    }
    let ends_in = |expr: &Expr, name: &str| matches!(expr, Expr::Path(path) if path.path.segments.last().is_some_and(|last| last.ident == name));
    match call.args.first()? {
        Expr::Call(source) if ends_in(&source.func, "AutoFor") => Some(source.args.to_token_stream().to_string()),
        source if ends_in(source, "Auto") => Some(String::new()),
        _ => None,
    }
}

/// Reports every dialog in `body` whose place changes with what the bodies in `before` and the nodes ahead of it show.
/// `known` holds on the way to `body`.
fn judge<'n>(body: &'n [Node], before: &mut Vec<&'n [Node]>, known: &mut Vec<Fact>, shifted: &mut Vec<Span>) {
    for (at, node) in body.iter().enumerate() {
        before.push(&body[..at]);
        match node {
            Node::Show(shown) => {
                let mut tally = Tally { place: &shown.place, first: None, varies: false, left: STEPS };
                tally.start(before, None, known);
                if tally.varies {
                    shifted.push(shown.at);
                }
            }
            Node::Branch(ways) => {
                for way in ways {
                    let outer = known.len();
                    known.extend(way.facts.iter().cloned());
                    judge(&way.body, before, known, shifted);
                    known.truncate(outer);
                }
            }
            Node::Loop { body, .. } => judge(body, before, known, shifted),
            Node::Jump => {}
        }
        before.pop();
    }
}

/// The nodes a [`Tally`] follows for one dialog. A dialog that needs more is not reported.
const STEPS: usize = 10_000;

/// Follows every way to a dialog and compares how many dialogs of its place each one shows.
struct Tally<'p> {
    place: &'p Place,
    /// The count on the first way that reached the dialog.
    first: Option<usize>,
    varies: bool,
    left: usize,
}

/// What is left of a way: `nodes`, then `next`.
struct Rest<'n> {
    nodes: &'n [Node],
    next: Option<&'n Rest<'n>>,
}

impl Tally<'_> {
    /// Follows the bodies in `before`, one after the other, and then `next`.
    fn start(&mut self, before: &[&[Node]], next: Option<&Rest<'_>>, known: &mut Vec<Fact>) {
        match before.split_last() {
            Some((nodes, outer)) => self.start(outer, Some(&Rest { nodes, next }), known),
            None => self.follow(next, 0, known),
        }
    }

    /// Follows `rest` from where `sum` dialogs were shown and `known` holds.
    fn follow(&mut self, rest: Option<&Rest<'_>>, sum: usize, known: &mut Vec<Fact>) {
        if self.varies || self.left == 0 {
            return;
        }
        self.left -= 1;
        let Some(&Rest { nodes, next }) = rest else {
            self.varies = *self.first.get_or_insert(sum) != sum;
            return;
        };
        let Some((node, nodes)) = nodes.split_first() else {
            self.follow(next, sum, known);
            return;
        };
        let after = Rest { nodes, next };
        let after = Some(&after);
        match node {
            Node::Show(shown) => self.follow(after, sum + usize::from(shown.place == *self.place), known),
            Node::Branch(ways) if self.matters(node) => {
                for way in ways {
                    let taken = taken(&way.facts, known);
                    if taken == Some(false) {
                        continue;
                    }
                    let outer = known.len();
                    known.extend(way.facts.iter().cloned());
                    self.follow(Some(&Rest { nodes: &way.body, next: after }), sum, known);
                    known.truncate(outer);
                    if taken == Some(true) {
                        break;
                    }
                }
            }
            Node::Loop { body, fixed } if self.matters(node) => {
                if *fixed {
                    self.follow(Some(&Rest { nodes: body, next: after }), sum, known);
                } else {
                    self.follow(after, sum, known);
                    self.follow(after, sum + 1, known);
                }
            }
            Node::Branch(_) | Node::Loop { .. } => self.follow(after, sum, known),
            Node::Jump => {}
        }
    }

    /// Whether `node` can change the count, or whether the dialog is reached.
    fn matters(&self, node: &Node) -> bool {
        match node {
            Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| self.matters(node))),
            Node::Jump => true,
            // A jump inside a loop may only leave the loop.
            Node::Show(_) | Node::Loop { .. } => self.shows(node),
        }
    }

    /// Whether `node` shows a dialog of the place on some way.
    fn shows(&self, node: &Node) -> bool {
        match node {
            Node::Show(shown) => shown.place == *self.place,
            Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| self.shows(node))),
            Node::Loop { body, .. } => body.iter().any(|node| self.shows(node)),
            Node::Jump => false,
        }
    }
}

/// Whether the way with `facts` is taken where `known` holds; `None` when `known` does not say.
fn taken(facts: &[Fact], known: &[Fact]) -> Option<bool> {
    let truths: Vec<_> = facts.iter().map(|fact| truth(fact, known)).collect();
    if truths.contains(&Some(false)) {
        Some(false)
    } else if truths.is_empty() || truths.contains(&None) {
        None
    } else {
        Some(true)
    }
}

/// Whether `fact` is true where `known` holds. A subject with one value is taken to have none of the others.
fn truth(fact: &Fact, known: &[Fact]) -> Option<bool> {
    // The compiler decides a `cfg!`, so either way is the same in every pass.
    if fact.subject.starts_with("cfg !") {
        return Some(fact.holds);
    }
    known.iter().filter(|known| known.subject == fact.subject).find_map(|known| {
        if known.value == fact.value {
            Some(known.holds == fact.holds)
        } else if known.holds {
            Some(!fact.holds)
        } else {
            None
        }
    })
}

/// What holds where `cond` is true, and where it is false. A false `a && b` says nothing of either.
fn both_ways(cond: &Expr) -> (Vec<Fact>, Vec<Fact>) {
    let mut facts = Vec::new();
    conjuncts(cond, &mut facts);
    let fails = match facts.as_slice() {
        [one] => vec![Fact { holds: !one.holds, ..one.clone() }],
        _ => Vec::new(),
    };
    (facts, fails)
}

fn conjuncts(cond: &Expr, facts: &mut Vec<Fact>) {
    match cond {
        Expr::Paren(inner) => conjuncts(&inner.expr, facts),
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
            conjuncts(&both.left, facts);
            conjuncts(&both.right, facts);
        }
        cond => facts.push(fact(cond)),
    }
}

/// `cond` as a [`Fact`]: a comparison and a pattern name their subject, and anything else is a subject that is `true`.
fn fact(cond: &Expr) -> Fact {
    let new = |subject, value: String, holds| Fact { subject, value, holds };
    match cond {
        Expr::Paren(inner) => fact(&inner.expr),
        Expr::Unary(not) if matches!(not.op, UnOp::Not(_)) => {
            let (_, fails) = both_ways(&not.expr);
            fails.into_iter().next().unwrap_or_else(|| new(text(cond), "true".to_owned(), true))
        }
        Expr::Binary(compared) if matches!(compared.op, BinOp::Eq(_)) => new(subject(&compared.left), text(plain(&compared.right)), true),
        Expr::Binary(compared) if matches!(compared.op, BinOp::Ne(_)) => new(subject(&compared.left), text(plain(&compared.right)), false),
        Expr::Let(bound) => new(subject(&bound.expr), text(&bound.pat), true),
        Expr::MethodCall(call) if call.method == "is_some" => new(subject(&call.receiver), "is_some".to_owned(), true),
        Expr::MethodCall(call) if call.method == "is_none" => new(subject(&call.receiver), "is_some".to_owned(), false),
        Expr::Macro(called) if called.mac.path.is_ident("matches") => {
            matched(&called.mac.tokens).unwrap_or_else(|| new(text(cond), "true".to_owned(), true))
        }
        _ => new(text(cond), "true".to_owned(), true),
    }
}

/// `matches!(subject, pattern)` as a [`Fact`].
fn matched(tokens: &TokenStream) -> Option<Fact> {
    let mut rest = tokens.clone().into_iter();
    let looked: TokenStream = rest.by_ref().take_while(|token| !matches!(token, TokenTree::Punct(comma) if comma.as_char() == ',')).collect();
    let looked = syn::parse2::<Expr>(looked).ok()?;
    Some(Fact { subject: subject(&looked), value: rest.collect::<TokenStream>().to_string(), holds: true })
}

fn arm_facts(subject: &str, arm: &Arm) -> Vec<Fact> {
    let mut facts = Vec::new();
    // A bare name is a binding, or a constant this rule does not tell from one.
    if !matches!(arm.pat, Pat::Wild(_) | Pat::Ident(_)) {
        facts.push(Fact { subject: subject.to_owned(), value: text(&arm.pat), holds: true });
    }
    if let Some((_, guard)) = &arm.guard {
        conjuncts(guard, &mut facts);
    }
    facts
}

/// The expression a condition looks at, without the calls that only borrow it.
fn subject(expr: &Expr) -> String {
    let mut expr = plain(expr);
    while let Expr::MethodCall(call) = expr
        && ["as_ref", "as_mut", "as_deref", "as_deref_mut"].iter().any(|borrow| call.method == borrow)
    {
        expr = plain(&call.receiver);
    }
    text(expr)
}

/// `expr` without parentheses, borrows and dereferences.
fn plain(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Paren(inner) => &inner.expr,
            Expr::Reference(inner) => &inner.expr,
            Expr::Unary(inner) if matches!(inner.op, UnOp::Deref(_)) => &inner.expr,
            expr => return expr,
        };
    }
}

fn text(tokens: &impl ToTokens) -> String {
    tokens.to_token_stream().to_string()
}
