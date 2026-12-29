//! `contract/dialog-id`: a `Dialog` shown after one that is not always shown has an id of its own.
//!
//! An automatic id is the scope's id joined with the dialog's place among the automatic dialogs shown in that scope in
//! the pass. A dialog behind an `if` takes a place only in the passes that show it, so the next dialog's id changes
//! when it opens or closes, and the state kept under the id goes to the other dialog. A dialog closed through
//! `.opened(..)` keeps its place.
//!
//! The rule counts the dialogs shown before each one and reports it where the count is not the same on every way to it.
//! It reads one function at a time and does not follow calls. Conditions are compared as text: those on one subject
//! with different values are taken to exclude each other, also when the subject is written in between, when a `let`
//! gives its name to another value, or when two patterns such as `Some(1..=5)` and `Some(3)` overlap. The last
//! assignment to a dialog's local decides its id on every way, a dialog in the guard of a `match` arm counts for that
//! arm alone, and a child made from a `Ui` counts as a scope of its own. A dialog is not compared with the ones that
//! earlier rounds of a loop around it show. A labeled `break` out of an outer loop counts only the round that it ends.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprAssign, ExprAsync, ExprBinary, ExprBlock, ExprBreak, ExprCall, ExprClosure, ExprContinue, ExprForLoop,
    ExprIf, ExprLoop, ExprMatch, ExprMethodCall, ExprPath, ExprReturn, ExprWhile, ImplItem, Item, Label, Lifetime, Local, Macro, Pat, PatIdent,
    TraitItem, UnOp,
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
    let mut reader =
        Reader { include_tests: cx.include_tests, nodes: Vec::new(), names: Vec::new(), loops: Vec::new(), bound: 0, shifted: Vec::new() };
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
    /// A loop, or a block with a label. `id` is the number of loops and labeled blocks around it.
    Loop {
        id: usize,
        rounds: Rounds,
        body: Vec<Node>,
    },
    /// Nothing after it in the body runs.
    Jump(Jump),
}

/// How often the body of a [`Node::Loop`] runs, when no jump leaves it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rounds {
    /// A block with a label.
    Block,
    /// A `for` over an array of this many elements.
    Written(usize),
    /// Any number of times, or never.
    Any,
    /// `loop`, which only a jump leaves.
    Endless,
}

#[derive(Clone, Copy)]
enum Jump {
    /// Leaves the function.
    Out,
    /// Leaves the [`Node::Loop`] with this id.
    Break(usize),
    /// Ends the round of the [`Node::Loop`] with this id.
    Continue(usize),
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

/// `subject` has one of `values`, or has another one.
#[derive(Clone, PartialEq, Eq)]
struct Fact {
    subject: String,
    values: Vec<String>,
    holds: bool,
}

/// The value of a condition that is true.
const TRUE: &str = "true";

/// Starts the subject of a condition that the build decides: it is the same in every pass.
const BUILD: &str = "build: ";

impl Fact {
    fn new(subject: String, value: &str, holds: bool) -> Self {
        Self { subject, values: vec![value.to_owned()], holds }
    }

    /// `subject` has one of `values`. `None`, `Err` and `false` are written as the other value of the type, which does
    /// not hold.
    fn one_of(subject: String, values: Vec<String>) -> Self {
        for (value, other) in [("None", "Some"), ("Err", "Ok"), ("false", TRUE)] {
            if values == [value] {
                return Self::new(subject, other, false);
            }
        }
        Self { subject, values, holds: true }
    }

    fn not(&self) -> Self {
        Self { holds: !self.holds, ..self.clone() }
    }
}

/// A dialog before it is shown.
#[derive(Clone)]
struct Built {
    /// The [`Place::source`] of an automatic id; `None` for a dialog with an id of its own.
    source: Option<String>,
    at: Span,
}

struct Binding {
    name: String,
    id: usize,
    dialog: Option<Built>,
    /// The text and root binding of the field this local refers to.
    field: Option<(String, usize)>,
    /// Bound by a `for`, with another value in each round.
    in_rounds: bool,
}

/// A loop or a labeled block around the code that is read.
struct Around {
    label: Option<String>,
    rounds: Rounds,
}

/// Reads each function, and each closure on its own, into [`Node`]s and judges them.
struct Reader {
    include_tests: bool,
    nodes: Vec<Node>,
    names: Vec<Binding>,
    loops: Vec<Around>,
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
        let outer = std::mem::take(&mut self.loops);
        let body = self.gather(read);
        self.loops = outer;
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

    fn bind(&mut self, name: String, dialog: Option<Built>) {
        self.bound += 1;
        self.names.push(Binding { name, id: self.bound, dialog, field: None, in_rounds: false });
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

    /// Adds the loop or labeled block whose body `read` reads.
    fn looped(&mut self, label: Option<&Label>, rounds: Rounds, read: impl FnOnce(&mut Self)) {
        let id = self.loops.len();
        self.loops.push(Around { label: label.map(|label| label.name.ident.to_string()), rounds });
        let body = self.gather(read);
        self.loops.pop();
        if !body.is_empty() && rounds != Rounds::Written(0) {
            self.nodes.push(Node::Loop { id, rounds, body });
        }
    }

    /// The id of the loop or block that a `break` or `continue` with `label` refers to.
    fn target(&self, label: Option<&Lifetime>) -> Option<usize> {
        self.loops.iter().rposition(|around| match label {
            Some(label) => around.label.as_ref().is_some_and(|name| label.ident == name),
            None => around.rounds != Rounds::Block,
        })
    }

    /// The dialog `expr` builds, or holds in a local.
    fn built(&self, mut expr: &Expr) -> Option<Built> {
        let mut source: Option<Option<String>> = None;
        let dialog = loop {
            match expr {
                Expr::MethodCall(call) => {
                    let method = call.method.to_string();
                    if SHOWS.contains(&method.as_str()) {
                        return None;
                    }
                    // The last call decides, and the chain is read from its end.
                    if source.is_none() && matches!(method.as_str(), "id" | "id_salt" | "id_source") {
                        source = Some(automatic_source(call));
                    }
                    expr = &call.receiver;
                }
                Expr::Paren(inner) => expr = &inner.expr,
                Expr::Call(call) if builds_dialog(call) => break Built { source: Some(String::new()), at: call.func.span() },
                Expr::Path(path) => break self.named(path)?.dialog.clone()?,
                _ => return None,
            }
        };
        Some(Built { source: source.unwrap_or(dialog.source), at: dialog.at })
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
        let named = self.named(path);
        let binding = named.map_or(0, |binding| binding.id);
        let written = text(ui);
        if let Some((field, binding)) = named.and_then(|binding| binding.field.as_ref())
            && let Some(suffix) = written.strip_prefix(text(path).as_str())
        {
            return Some(Place { ui: format!("{field}{suffix}"), binding: *binding, source });
        }
        let ui = if binding != 0 && matches!(ui, Expr::Path(_)) { String::new() } else { written };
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

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs: &[Attribute] = match item {
            ImplItem::Fn(item) => &item.attrs,
            ImplItem::Const(item) => &item.attrs,
            _ => &[],
        };
        if !self.skipped(attrs) {
            self.item(|reader| visit::visit_impl_item(reader, item));
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attrs: &[Attribute] = match item {
            TraitItem::Fn(item) => &item.attrs,
            TraitItem::Const(item) => &item.attrs,
            _ => &[],
        };
        if !self.skipped(attrs) {
            self.item(|reader| visit::visit_trait_item(reader, item));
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

    fn visit_expr_block(&mut self, block: &'ast ExprBlock) {
        if let Some(label) = &block.label {
            self.looped(Some(label), Rounds::Block, |reader| reader.visit_block(&block.block));
        } else {
            self.visit_block(&block.block);
        }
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
            let fits = pattern(&subject(&init.expr, &self.names), &local.pat);
            let fails = fits.iter().map(Fact::not).collect();
            self.branch(vec![Way { facts: fails, body }, Way { facts: fits.into_iter().collect(), body: Vec::new() }]);
        }
        let pat = match &local.pat {
            Pat::Type(typed) => &*typed.pat,
            pat => pat,
        };
        match pat {
            Pat::Ident(name) if name.subpat.is_none() => {
                let dialog = self.built(&init.expr);
                let (reborrowed, field) = match plain(&init.expr) {
                    Expr::Path(path) => self.named(path).map_or((None, None), |binding| (Some(binding.id), binding.field.clone())),
                    expr @ Expr::Field(_) => (None, self.place(expr, String::new()).map(|place| (place.ui, place.binding))),
                    _ => (None, None),
                };
                self.bind(name.ident.to_string(), dialog);
                if let Some(binding) = self.names.last_mut() {
                    binding.id = reborrowed.unwrap_or(binding.id);
                    binding.field = field;
                }
            }
            pat => self.visit_pat(pat),
        }
    }

    /// `dialog = dialog.id_salt(..)`: the dialog counts as one with an id from there on, also where the way is not taken.
    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        visit::visit_expr_assign(self, assign);
        let Expr::Path(path) = &*assign.left else { return };
        let Some(name) = path.path.get_ident() else { return };
        let dialog = self.built(&assign.right);
        if let Some(binding) = self.names.iter_mut().rev().find(|binding| name == &binding.name) {
            binding.dialog = dialog;
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, call);
        if SHOWS.iter().any(|show| call.method == show)
            && let Some(ui) = call.args.first()
            && let Some(dialog) = self.built(&call.receiver)
            && let Some(source) = dialog.source
            && let Some(place) = self.place(ui, source)
        {
            self.nodes.push(Node::Show(Shown { place, at: dialog.at }));
        }
    }

    /// The right side of `&&` and `||` runs on one result of the left side only.
    fn visit_expr_binary(&mut self, binary: &'ast ExprBinary) {
        let left = matches!(binary.op, BinOp::And(_) | BinOp::Or(_)).then(|| both_ways(&binary.left, &self.names));
        self.visit_expr(&binary.left);
        let body = self.gather(|reader| reader.visit_expr(&binary.right));
        if let Some((then, other)) = left {
            let (runs, mut ways) = if matches!(binary.op, BinOp::And(_)) {
                let skips = misses(&then);
                (then, skips)
            } else {
                (other, vec![Way { facts: then, body: Vec::new() }])
            };
            ways.push(Way { facts: runs, body });
            self.branch(ways);
        } else {
            self.nodes.extend(body);
        }
    }

    fn visit_expr_if(&mut self, branch: &'ast ExprIf) {
        let (holds, fails) = both_ways(&branch.cond, &self.names);
        let then = self.scoped(|reader| {
            reader.visit_expr(&branch.cond);
            reader.gather(|reader| reader.visit_block(&branch.then_branch))
        });
        let other = self.gather(|reader| {
            if let Some((_, other)) = &branch.else_branch {
                reader.visit_expr(other);
            }
        });
        let mut ways = if other.is_empty() { misses(&holds) } else { vec![Way { facts: fails, body: other }] };
        ways.insert(0, Way { facts: holds, body: then });
        self.branch(ways);
    }

    fn visit_expr_match(&mut self, matched: &'ast ExprMatch) {
        self.visit_expr(&matched.expr);
        let subject = subject(&matched.expr, &self.names);
        let (mut ways, mut passed) = (Vec::new(), Vec::new());
        for arm in &matched.arms {
            let body = self.scoped(|reader| reader.gather(|reader| visit::visit_arm(reader, arm)));
            ways.push(Way { facts: arm_facts(&subject, arm, &mut passed, &self.names), body });
        }
        self.branch(ways);
    }

    fn visit_expr_for_loop(&mut self, looped: &'ast ExprForLoop) {
        self.visit_expr(&looped.expr);
        let rounds = match plain(&looped.expr) {
            Expr::Array(array) => Rounds::Written(array.elems.len()),
            _ => Rounds::Any,
        };
        self.scoped(|reader| {
            let outer = reader.names.len();
            reader.visit_pat(&looped.pat);
            for binding in reader.names.iter_mut().skip(outer) {
                binding.in_rounds = true;
            }
            reader.looped(looped.label.as_ref(), rounds, |reader| reader.visit_block(&looped.body));
        });
    }

    fn visit_expr_while(&mut self, looped: &'ast ExprWhile) {
        self.scoped(|reader| {
            reader.looped(looped.label.as_ref(), Rounds::Any, |reader| {
                reader.visit_expr(&looped.cond);
                reader.visit_block(&looped.body);
            });
        });
    }

    fn visit_expr_loop(&mut self, looped: &'ast ExprLoop) {
        self.looped(looped.label.as_ref(), Rounds::Endless, |reader| reader.visit_block(&looped.body));
    }

    fn visit_expr_return(&mut self, jump: &'ast ExprReturn) {
        visit::visit_expr_return(self, jump);
        self.nodes.push(Node::Jump(Jump::Out));
    }

    fn visit_expr_break(&mut self, jump: &'ast ExprBreak) {
        visit::visit_expr_break(self, jump);
        self.nodes.push(Node::Jump(self.target(jump.label.as_ref()).map_or(Jump::Out, Jump::Break)));
    }

    fn visit_expr_continue(&mut self, jump: &'ast ExprContinue) {
        self.nodes.push(Node::Jump(self.target(jump.label.as_ref()).map_or(Jump::Out, Jump::Continue)));
    }

    fn visit_macro(&mut self, called: &'ast Macro) {
        if called.path.segments.last().is_some_and(|last| PANICS.iter().any(|name| last.ident == name)) {
            self.nodes.push(Node::Jump(Jump::Out));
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
        Expr::Call(source) if source.args.is_empty() && ends_in(&source.func, "default") => {
            let Expr::Path(path) = &*source.func else { return None };
            let owner = path.path.segments.iter().rev().nth(1)?;
            (owner.ident == "IdSource" || owner.ident == "Default").then(String::new)
        }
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
                let mut tally = Tally { place: &shown.place, counts: Vec::new(), varies: false, left: STEPS, deeper: DEPTH };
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
            Node::Jump(_) => {}
        }
        before.pop();
    }
}

/// The nodes a [`Tally`] follows for one dialog. A dialog that needs more is not reported.
const STEPS: usize = 10_000;

/// The branches and loops a [`Tally`] follows on one way. A dialog behind more is not reported.
const DEPTH: usize = 256;

/// Follows every way to a dialog and compares how many dialogs of its place each one shows.
struct Tally<'p> {
    place: &'p Place,
    /// The counts on the ways that reached the dialog, each with what holds of the build there.
    counts: Vec<(Vec<Fact>, usize)>,
    varies: bool,
    left: usize,
    deeper: usize,
}

/// What is left of a way: `nodes`, then `next`.
#[derive(Clone, Copy)]
struct Rest<'n> {
    nodes: &'n [Node],
    /// Set where `nodes` is what is left of the body of a [`Node::Loop`].
    round: Option<Round>,
    next: Option<&'n Rest<'n>>,
}

/// The body of the [`Node::Loop`] with this id, entered where `start` dialogs were shown.
#[derive(Clone, Copy)]
struct Round {
    id: usize,
    rounds: Rounds,
    start: usize,
    /// A `break` left the loop.
    left: bool,
}

impl Round {
    /// The count after the loop, where this round ends at `sum`. `None` for a round of an open loop that shows nothing
    /// and is not left: it adds no count to the ways that leave the loop.
    fn total(self, sum: usize) -> Option<usize> {
        if self.left {
            return Some(sum);
        }
        let shown = sum.saturating_sub(self.start);
        match self.rounds {
            Rounds::Block => Some(sum),
            Rounds::Written(rounds) => Some(self.start.saturating_add(shown.saturating_mul(rounds))),
            // Another round shows more.
            Rounds::Any | Rounds::Endless => (shown > 0).then_some(sum.saturating_add(1)),
        }
    }
}

impl<'n> Rest<'n> {
    /// What is left after `jump`; `None` where the way does not reach the dialog.
    fn after(self, jump: Jump) -> Option<Self> {
        let (id, left) = match jump {
            Jump::Out => return None,
            Jump::Break(id) => (id, true),
            Jump::Continue(id) => (id, false),
        };
        let mut around = self;
        loop {
            match around.round {
                Some(round) if round.id == id => return Some(Self { nodes: &[], round: Some(Round { left, ..round }), next: around.next }),
                _ => around = *around.next?,
            }
        }
    }
}

impl Tally<'_> {
    /// Follows the bodies in `before`, one after the other, and then `next`.
    fn start(&mut self, before: &[&[Node]], next: Option<&Rest<'_>>, known: &mut Vec<Fact>) {
        match before.split_last() {
            Some((nodes, outer)) => self.start(outer, Some(&Rest { nodes, round: None, next }), known),
            None => self.follow(Rest { nodes: &[], round: None, next }, 0, known),
        }
    }

    /// Follows `rest` from where `sum` dialogs were shown and `known` holds.
    fn follow(&mut self, mut rest: Rest<'_>, mut sum: usize, known: &mut Vec<Fact>) {
        while !self.varies && self.left > 0 {
            self.left -= 1;
            let Some((node, nodes)) = rest.nodes.split_first() else {
                let Some(next) = rest.next else {
                    self.reached(sum, known);
                    return;
                };
                if let Some(round) = rest.round {
                    let Some(total) = round.total(sum) else { return };
                    sum = total;
                }
                rest = *next;
                continue;
            };
            rest.nodes = nodes;
            match node {
                Node::Show(shown) => sum = sum.saturating_add(usize::from(shown.place == *self.place)),
                Node::Branch(ways) if self.matters(node) => {
                    self.fork(ways, rest, sum, known);
                    return;
                }
                Node::Loop { id, rounds, body } if self.matters(node) => {
                    if *rounds == Rounds::Any {
                        self.enter(rest, sum, known);
                    }
                    let round = Some(Round { id: *id, rounds: *rounds, start: sum, left: false });
                    self.enter(Rest { nodes: body, round, next: Some(&rest) }, sum, known);
                    return;
                }
                Node::Branch(_) | Node::Loop { .. } => {}
                Node::Jump(jump) => {
                    let Some(after) = rest.after(*jump) else { return };
                    rest = after;
                }
            }
        }
    }

    /// Follows each of `ways` that `known` does not exclude, and then `after`.
    fn fork(&mut self, ways: &[Way], after: Rest<'_>, sum: usize, known: &mut Vec<Fact>) {
        for way in ways {
            let taken = taken(&way.facts, known);
            if taken == Some(false) {
                continue;
            }
            let outer = known.len();
            known.extend(way.facts.iter().cloned());
            self.enter(Rest { nodes: &way.body, round: None, next: Some(&after) }, sum, known);
            known.truncate(outer);
            if taken == Some(true) {
                break;
            }
        }
    }

    /// Follows `rest` one level deeper, and gives up on the dialog where that is too deep.
    fn enter(&mut self, rest: Rest<'_>, sum: usize, known: &mut Vec<Fact>) {
        if self.deeper == 0 {
            self.left = 0;
            return;
        }
        self.deeper -= 1;
        self.follow(rest, sum, known);
        self.deeper += 1;
    }

    /// Compares `sum` with the counts on the other ways that are in the same build.
    fn reached(&mut self, sum: usize, known: &[Fact]) {
        let build: Vec<_> = known.iter().filter(|fact| fact.subject.starts_with(BUILD)).cloned().collect();
        self.varies = self.counts.iter().any(|(other, count)| *count != sum && build.iter().all(|fact| truth(fact, other) != Some(false)));
        if !self.counts.iter().any(|(other, _)| *other == build) {
            self.counts.push((build, sum));
        }
    }

    /// Whether `node` can change the count, or whether the dialog is reached.
    fn matters(&self, node: &Node) -> bool {
        match node {
            Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| self.matters(node))),
            Node::Jump(_) => true,
            Node::Show(_) => self.shows(node),
            Node::Loop { id, body, .. } => self.shows(node) || body.iter().any(|node| leaves(node, *id)),
        }
    }

    /// Whether `node` shows a dialog of the place on some way.
    fn shows(&self, node: &Node) -> bool {
        match node {
            Node::Show(shown) => shown.place == *self.place,
            Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| self.shows(node))),
            Node::Loop { body, .. } => body.iter().any(|node| self.shows(node)),
            Node::Jump(_) => false,
        }
    }
}

/// Whether a jump in `node` goes further out than the [`Node::Loop`] with `id`.
fn leaves(node: &Node, id: usize) -> bool {
    match node {
        Node::Show(_) => false,
        Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| leaves(node, id))),
        Node::Loop { body, .. } => body.iter().any(|node| leaves(node, id)),
        Node::Jump(Jump::Out) => true,
        Node::Jump(Jump::Break(to) | Jump::Continue(to)) => *to < id,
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

/// Whether `fact` is true where `known` holds. A subject with one value is taken to have none of the others, except
/// that `Some` stands for every `Some(..)`.
fn truth(fact: &Fact, known: &[Fact]) -> Option<bool> {
    known.iter().filter(|known| known.subject == fact.subject).find_map(|known| {
        let within = if known.holds {
            if all_covered(&known.values, &fact.values) {
                Some(true)
            } else if overlap(&known.values, &fact.values) {
                None
            } else {
                Some(false)
            }
        } else {
            all_covered(&fact.values, &known.values).then_some(false)
        };
        within.map(|within| within == fact.holds)
    })
}

/// Whether `value` is `wide`, or `wide` with fields, as `Some (3)` is a `Some`.
fn covers(wide: &str, value: &str) -> bool {
    value.strip_prefix(wide).is_some_and(|fields| fields.is_empty() || fields.starts_with(" (") || fields.starts_with(" {"))
}

fn all_covered(values: &[String], by: &[String]) -> bool {
    values.iter().all(|value| by.iter().any(|wide| covers(wide, value)))
}

fn overlap(one: &[String], other: &[String]) -> bool {
    one.iter().any(|one| other.iter().any(|other| covers(one, other) || covers(other, one)))
}

/// What holds where `cond` is true, and where it is false. A false `a && b` is a fact of its own and says nothing of
/// either. `names` are the ones bound around `cond`.
fn both_ways(cond: &Expr, names: &[Binding]) -> (Vec<Fact>, Vec<Fact>) {
    let mut facts = Vec::new();
    conjuncts(cond, names, &mut facts);
    let whole = match facts.as_slice() {
        [one] => one.clone(),
        _ => {
            let whole = opaque(cond, names);
            facts.push(whole.clone());
            whole
        }
    };
    (facts, vec![whole.not()])
}

/// The ways on which nothing runs because a condition is false. `holds` is what [`both_ways`] gives where it is true: a
/// way for each part of an `a && b` that is the first false one, so that the parts before it are known too.
fn misses(holds: &[Fact]) -> Vec<Way> {
    let Some((whole, parts)) = holds.split_last() else { return Vec::new() };
    if parts.is_empty() {
        return vec![Way { facts: vec![whole.not()], body: Vec::new() }];
    }
    let first_false = |(at, part): (usize, &Fact)| {
        let facts = parts.iter().take(at).cloned().chain([part.not(), whole.not()]).collect();
        Way { facts, body: Vec::new() }
    };
    parts.iter().enumerate().map(first_false).collect()
}

/// Adds what holds where `cond` is true.
fn conjuncts(cond: &Expr, names: &[Binding], facts: &mut Vec<Fact>) {
    match cond {
        Expr::Paren(inner) => conjuncts(&inner.expr, names, facts),
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
            conjuncts(&both.left, names, facts);
            conjuncts(&both.right, names, facts);
        }
        Expr::MethodCall(call) if call.method == "is_some_and" || call.method == "is_ok_and" => {
            let value = if call.method == "is_some_and" { "Some" } else { "Ok" };
            facts.extend([Fact::new(subject(&call.receiver, names), value, true), opaque(cond, names)]);
        }
        Expr::Macro(called) if called.mac.path.is_ident("matches") => match called.mac.parse_body_with(matches_input) {
            Ok((looked, pat, guard)) => {
                facts.push(pattern(&subject(&looked, names), &pat).unwrap_or_else(|| opaque(cond, names)));
                if let Some(guard) = guard {
                    conjuncts(&guard, names, facts);
                }
            }
            Err(_) => facts.push(opaque(cond, names)),
        },
        cond => facts.push(fact(cond, names)),
    }
}

/// A condition without parts as a [`Fact`]: a comparison and a pattern name their subject.
fn fact(cond: &Expr, names: &[Binding]) -> Fact {
    let compared = |compared: &ExprBinary| Fact::one_of(subject(&compared.left, names), vec![named_text(plain(&compared.right), names)]);
    let has = |call: &ExprMethodCall, value, holds| Fact::new(subject(&call.receiver, names), value, holds);
    match cond {
        Expr::Unary(not) if matches!(not.op, UnOp::Not(_)) => both_ways(&not.expr, names).1.pop().unwrap_or_else(|| opaque(cond, names)),
        Expr::Binary(equal) if matches!(equal.op, BinOp::Eq(_)) => compared(equal),
        Expr::Binary(differs) if matches!(differs.op, BinOp::Ne(_)) => compared(differs).not(),
        Expr::Let(bound) => pattern(&subject(&bound.expr, names), &bound.pat).unwrap_or_else(|| opaque(cond, names)),
        Expr::MethodCall(call) => match call.method.to_string().as_str() {
            "is_some" => has(call, "Some", true),
            "is_none" => has(call, "Some", false),
            "is_ok" => has(call, "Ok", true),
            "is_err" => has(call, "Ok", false),
            _ => opaque(cond, names),
        },
        _ => opaque(cond, names),
    }
}

/// `cond` as a [`Fact`] that only the same condition is compared with.
fn opaque(cond: &Expr, names: &[Binding]) -> Fact {
    Fact::new(subject(cond, names), TRUE, true)
}

/// Whether `cond` is made of `cfg!(..)` alone, which the compiler decides.
fn of_build(cond: &Expr) -> bool {
    match cond {
        Expr::Paren(inner) => of_build(&inner.expr),
        Expr::Unary(not) if matches!(not.op, UnOp::Not(_)) => of_build(&not.expr),
        Expr::Binary(both) if matches!(both.op, BinOp::And(_) | BinOp::Or(_)) => of_build(&both.left) && of_build(&both.right),
        Expr::Macro(called) => called.mac.path.is_ident("cfg"),
        _ => false,
    }
}

/// The subject, the pattern and the guard of a `matches!`.
fn matches_input(input: ParseStream<'_>) -> syn::Result<(Expr, Pat, Option<Expr>)> {
    let looked = input.parse()?;
    input.parse::<syn::Token![,]>()?;
    let pat = Pat::parse_multi_with_leading_vert(input)?;
    let guard = if input.parse::<Option<syn::Token![if]>>()?.is_some() { Some(input.parse()?) } else { None };
    input.parse::<Option<syn::Token![,]>>()?;
    Ok((looked, pat, guard))
}

/// What holds of `subject` where `pat` matches; `None` when `pat` matches every value.
fn pattern(subject: &str, pat: &Pat) -> Option<Fact> {
    let mut values = Vec::new();
    cases(pat, &mut values).then(|| Fact::one_of(subject.to_owned(), values))
}

/// Adds the values that `pat` matches; `false` when it matches every value.
fn cases(pat: &Pat, values: &mut Vec<String>) -> bool {
    let value = match pat {
        Pat::Or(any) => return any.cases.iter().all(|case| cases(case, values)),
        Pat::Paren(inner) => return cases(&inner.pat, values),
        Pat::Reference(inner) => return cases(&inner.pat, values),
        Pat::Type(inner) => return cases(&inner.pat, values),
        Pat::Ident(PatIdent { subpat: Some((_, inner)), .. }) => return cases(inner, values),
        pat if fits_all(pat) => return false,
        // Without a condition on its fields, a variant is told by its name.
        Pat::TupleStruct(variant) if variant.elems.iter().all(fits_all) => text(&variant.path),
        Pat::Struct(variant) if variant.fields.iter().all(|field| fits_all(&field.pat)) => text(&variant.path),
        pat => text(pat),
    };
    values.push(value);
    true
}

/// Whether `pat` matches every value. A bare name is a binding, unless it is written as a constant or a variant is.
fn fits_all(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) | Pat::Rest(_) => true,
        Pat::Ident(name) => name.subpat.is_none() && !name.ident.to_string().starts_with(char::is_uppercase),
        Pat::Paren(inner) => fits_all(&inner.pat),
        Pat::Reference(inner) => fits_all(&inner.pat),
        Pat::Type(inner) => fits_all(&inner.pat),
        Pat::Tuple(all) => all.elems.iter().all(fits_all),
        _ => false,
    }
}

/// What holds in `arm`. `passed` records facts that hold when earlier arms are skipped.
fn arm_facts(subject: &str, arm: &Arm, passed: &mut Vec<Fact>, names: &[Binding]) -> Vec<Fact> {
    let fits = pattern(subject, &arm.pat);
    let mut facts: Vec<Fact> = match &fits {
        Some(fact) => passed
            .iter()
            .filter(|passed| passed.subject != fact.subject || (!passed.holds && overlap(&passed.values, &fact.values)))
            .chain([fact])
            .cloned()
            .collect(),
        None => passed.clone(),
    };
    if let Some((_, guard)) = &arm.guard {
        if fits.is_none() {
            let (when_true, when_false) = both_ways(guard, names);
            facts.extend(when_true);
            passed.extend(when_false);
        } else {
            conjuncts(guard, names, &mut facts);
        }
    } else if let Some(fact) = fits {
        passed.push(fact.not());
    }
    facts
}

/// The expression a condition looks at, without the calls that only borrow it.
fn subject(expr: &Expr, names: &[Binding]) -> String {
    let mut expr = plain(expr);
    while let Expr::MethodCall(call) = expr
        && ["as_ref", "as_mut", "as_deref", "as_deref_mut"].iter().any(|borrow| call.method == borrow)
    {
        expr = plain(&call.receiver);
    }
    if of_build(expr) { format!("{BUILD}{}", text(expr)) } else { named_text(expr, names) }
}

/// The text of `expr`, and the ids of the names in it that a `for` binds.
fn named_text(expr: &Expr, names: &[Binding]) -> String {
    let mut out = text(expr);
    if names.iter().any(|binding| binding.in_rounds) {
        add_rounds(expr.to_token_stream(), names, &mut out);
    }
    out
}

fn add_rounds(tokens: TokenStream, names: &[Binding], out: &mut String) {
    let mut field = false;
    for token in tokens {
        match &token {
            TokenTree::Group(group) => add_rounds(group.stream(), names, out),
            TokenTree::Ident(name) if !field => {
                if let Some(binding) = names.iter().rev().find(|binding| name == &binding.name)
                    && binding.in_rounds
                {
                    out.push_str(&format!(" #{}", binding.id));
                }
            }
            _ => {}
        }
        field = matches!(&token, TokenTree::Punct(dot) if dot.as_char() == '.');
    }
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
