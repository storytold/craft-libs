//! `contract/dialog-id`: a `Dialog` shown after one that is not always shown has an id of its own.
//!
//! An automatic id is the scope's id joined with the dialog's place among the automatic dialogs shown in that scope in
//! the pass. A dialog behind an `if` takes a place only in the passes that show it, so the next dialog's id changes
//! when it opens or closes, and the state kept under the id goes to the other dialog. A dialog closed through
//! `.opened(..)` keeps its place.
//!
//! The rule counts the dialogs shown before each one and reports it where the count is not the same on every way to it.
//! It reads one function at a time and does not follow calls. Conditions are compared as text: those on one subject
//! with different values are taken to exclude each other unless a value refers to a name bound in a loop round. A
//! comparison of two values that the source does not give is compared as a whole.
//! A local has another value after a `let` or an assignment, unless that is made of the value before; an assignment in a
//! branch counts up to the end of the branch, and a write to a field is not seen. The rule treats some overlapping
//! patterns, such as `Some(1..=5)` and `Some(3)`, as distinct. A condition that ends a `loop` is not known after it.
//! The last assignment to a dialog's local decides its id on every way. A dialog in a
//! `match` guard counts for that arm alone, and a child made from a `Ui` counts as a scope of its own. The rule
//! compares a dialog with earlier rounds only after their loop ends. It follows the rounds of a `for` over an array
//! written in the loop one after the other. A labeled `break` out of any other outer loop counts only the round that
//! it ends.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use proc_macro2::{Delimiter, Spacing, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{
    Attribute, BinOp, Block, Expr, ExprAssign, ExprAsync, ExprBinary, ExprBlock, ExprBreak, ExprCall, ExprClosure, ExprContinue, ExprForLoop, ExprIf,
    ExprLet, ExprLit, ExprLoop, ExprMatch, ExprMethodCall, ExprPath, ExprReturn, ExprWhile, ImplItem, Item, Label, Lifetime, Lit, Local, Macro, Pat,
    PatIdent, TraitItem, UnOp,
};

use crate::harness::is_quoting;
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
    /// A `for` over an array of `count` elements. The names bound for a round have ids from `first` on.
    Written { count: usize, first: usize },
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
struct Place {
    /// The `Ui`, those that a branch before can have given the local in its place, and the assignments that can have given
    /// it to the local in the code. A dialog in a branch that assigns the local and one after the branch have the
    /// assignment in common.
    uis: Vec<Target>,
    /// The type given to `IdSource::AutoFor`; empty for a plain automatic id.
    source: String,
}

impl Place {
    /// Whether the two can be one `Ui` where `known` holds.
    fn meets(&self, other: &Self, known: &[Fact]) -> bool {
        let same = |one: &Target| other.uis.iter().any(|other| one.spot == other.spot && one.can_be_with(other, known));
        self.source == other.source && self.uis.iter().any(same)
    }
}

/// What a local can stand for.
#[derive(Clone, PartialEq, Eq)]
struct Target {
    spot: Spot,
    /// The cases in which it can stand for it.
    when: Vec<Case>,
}

impl Target {
    fn always(spot: Spot) -> Self {
        Self { spot, when: vec![Vec::new()] }
    }

    /// Whether both can stand for their `Ui` at once where `known` holds: not one in a branch and the other in its `else`.
    fn can_be_with(&self, other: &Self, known: &[Fact]) -> bool {
        let possible = |case: &&Case| taken(case, known) != Some(false);
        let fits = |one: &Case| other.when.iter().filter(possible).any(|other| taken(other, one) != Some(false));
        self.when.iter().filter(possible).any(fits)
    }
}

/// The fields of a `Ui` as written after the name of the local, empty for the local itself, and the binding of the local.
/// For an assignment, [`ASSIGNED`] and its number.
type Spot = (String, usize);

/// Starts the text of an assignment in a [`Spot`]. The fields of what the local holds follow.
const ASSIGNED: &str = "= ";

/// What holds together.
type Case = Vec<Fact>;

struct Way {
    /// The cases in which this way is taken; without one it never is.
    when: Vec<Case>,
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

/// Stands in the text of a condition before the id of each name in it that a round of a loop binds.
const IN_ROUND: char = '\u{1}';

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

    /// The fact in `rounds` of loops over arrays, each given as the first id it binds and its number. The names that a
    /// round binds are other ones in the next round.
    fn in_rounds(&self, rounds: &[(usize, usize)]) -> Self {
        let numbered = |written: &String| {
            let mut parts = written.split(IN_ROUND);
            let mut out = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let (id, rest) = part.split_at(part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len()));
                out.push(IN_ROUND);
                out.push_str(id);
                let id = id.parse().unwrap_or(0);
                for (_, at) in rounds.iter().filter(|(first, _)| *first <= id) {
                    out.push_str(&format!("@{at}"));
                }
                out.push_str(rest);
            }
            out
        };
        Self { subject: numbered(&self.subject), values: self.values.iter().map(numbered).collect(), holds: self.holds }
    }
}

/// The most cases kept of one condition. A condition with more is compared as a whole.
const CASES: usize = 64;

/// The cases in which a condition is true, and those in which it is false.
struct Sides {
    holds: Vec<Case>,
    fails: Vec<Case>,
}

impl Sides {
    fn of(fact: Fact) -> Self {
        Self { fails: vec![vec![fact.not()]], holds: vec![vec![fact]] }
    }

    fn not(self) -> Self {
        Self { holds: self.fails, fails: self.holds }
    }

    /// `self && other`; `None` when it has too many cases.
    fn and(&self, other: &Self) -> Option<Self> {
        let mut fails = self.fails.clone();
        fails.extend(cross(&self.holds, &other.fails)?);
        (fails.len() <= CASES).then_some(Self { holds: cross(&self.holds, &other.holds)?, fails })
    }
}

/// The cases in which one of `first` and one of `then` hold; `None` when there are too many.
fn cross(first: &[Case], then: &[Case]) -> Option<Vec<Case>> {
    let mut both = Vec::new();
    for one in first {
        for other in then.iter().filter(|other| taken(other, one) != Some(false)) {
            if both.len() == CASES {
                return None;
            }
            // `Some` says that it is not `None`.
            let told = |known: &Fact| {
                !known.holds && other.iter().any(|new| new.holds && new.subject == known.subject && !overlap(&known.values, &new.values))
            };
            let kept = one.iter().filter(|known| !told(known));
            both.push(kept.chain(other.iter().filter(|new| truth(new, one) != Some(true))).cloned().collect());
        }
    }
    Some(both)
}

/// A dialog before it is shown.
#[derive(Clone)]
struct Built {
    /// The [`Place::source`] of an automatic id; `None` for a dialog with an id of its own.
    source: Option<String>,
    at: Span,
}

/// Which value a name stands for. An assignment gives the name another one, in a branch up to the end of the branch.
#[derive(Clone, Default)]
struct Value {
    id: usize,
    /// The field this local refers to.
    field: Option<Spot>,
    /// The assignment that gave it this value, and what the branches before can have given it, with their assignments.
    assigned: Vec<Target>,
    /// Bound by a `for`, or in a round of one over an array, with another value in each round.
    in_rounds: bool,
    /// The [`origin`] of a name that a pattern or a `let` binds.
    origin: Option<String>,
}

impl Value {
    fn spot(&self) -> Spot {
        self.field.clone().unwrap_or_else(|| (String::new(), self.id))
    }

    /// Adds what a branch that is taken in the cases `when` gives the name.
    fn join(&mut self, given: Self, when: &[Case]) {
        let spot = given.spot();
        if spot != self.spot() {
            self.can_be(Target { spot, when: when.to_vec() });
        }
        for target in given.assigned {
            if self.assigned.contains(&target) {
                continue;
            }
            // With too many cases, the local can always stand for it.
            let when = if target.spot.0.starts_with(ASSIGNED) { None } else { cross(when, &target.when) };
            self.can_be(Target { spot: target.spot, when: when.unwrap_or_else(|| vec![Vec::new()]) });
        }
    }

    fn can_be(&mut self, target: Target) {
        match self.assigned.iter_mut().find(|known| known.spot == target.spot) {
            Some(known) if known.when.len() + target.when.len() > CASES => *known = Target::always(target.spot),
            Some(known) => known.when.extend(target.when),
            None => self.assigned.push(target),
        }
    }
}

#[derive(Clone, Default)]
struct Binding {
    name: String,
    dialog: Option<Built>,
    value: Value,
    /// The source gives its value, so it is the same in every pass.
    fixed: bool,
    mutable: bool,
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

    /// The nodes that `read` adds. They may not run, so the values that they give to names from outside end with them.
    fn gather(&mut self, read: impl FnOnce(&mut Self)) -> Vec<Node> {
        self.gather_in(&[Vec::new()], read)
    }

    /// As [`Self::gather`], for nodes that run in the cases `when`.
    fn gather_in(&mut self, when: &[Case], read: impl FnOnce(&mut Self)) -> Vec<Node> {
        let outer = std::mem::take(&mut self.nodes);
        let values: Vec<Value> = self.names.iter().map(|binding| binding.value.clone()).collect();
        read(self);
        for (binding, value) in self.names.iter_mut().zip(values) {
            let given = std::mem::replace(&mut binding.value, value);
            binding.value.join(given, when);
        }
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
        self.names.push(Binding { name, dialog, value: Value { id: self.bound, ..Value::default() }, ..Binding::default() });
    }

    /// Whether a round of a `for` over an array is around the code that is read.
    fn in_written_rounds(&self) -> bool {
        self.loops.iter().any(|around| matches!(around.rounds, Rounds::Written { .. }))
    }

    /// The value of `name` where `init` is it, by a `let` or, with `assigned`, by an assignment. A call in an assignment gives
    /// another value than the same text before it. A value that is made of the one before it, as in `open = open && asks`, is not told
    /// from that one.
    fn value_of(&mut self, name: &str, init: &Expr, assigned: bool) -> Value {
        self.bound += 1;
        let mut value = Value { id: self.bound, in_rounds: self.in_written_rounds(), ..Value::default() };
        match plain(init) {
            Expr::Path(path) => {
                if let Some(Value { id, field, assigned, .. }) = self.named(path).map(|binding| &binding.value) {
                    (value.id, value.field, value.assigned) = (*id, field.clone(), assigned.clone());
                }
            }
            expr @ Expr::Field(_) => {
                let mut uis = self.place(expr, String::new()).map(|place| place.uis).unwrap_or_default().into_iter();
                value.field = uis.next().map(|own| own.spot);
                value.assigned = uis.collect();
            }
            _ => {}
        }
        if assigned {
            value.assigned.push(Target::always((ASSIGNED.to_owned(), self.bound)));
        }
        let before = self.names.iter().rev().find(|binding| binding.name == name).map(|binding| &binding.value);
        if mentions(init.to_token_stream(), name) {
            if let Some(before) = before {
                value.origin.clone_from(&before.origin);
                if assigned && before.in_rounds {
                    value.id = before.id;
                }
                value.in_rounds &= !assigned || before.in_rounds;
            }
        } else if !value.in_rounds {
            let written = if assigned && !only_reads(init) { format!("{name} {}", self.bound) } else { name.to_owned() };
            value.origin = Some(origin(&subject(init, &self.names), &written));
        }
        value
    }

    /// Binds the names of `pat`, which is matched with `subject`.
    fn bind_to(&mut self, subject: &str, pat: &Pat) {
        let outer = self.names.len();
        self.visit_pat(pat);
        let origin = origin(subject, &told_apart(pat));
        for binding in self.names.iter_mut().skip(outer) {
            binding.value.origin = Some(origin.clone());
        }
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

    /// Adds a `break` out of the [`Node::Loop`] with `id` that only some passes reach.
    fn may_leave(&mut self, id: usize) {
        let always = || vec![Vec::new()];
        let end = Way { when: always(), body: vec![Node::Jump(Jump::Break(id))] };
        self.nodes.push(Node::Branch(vec![end, Way { when: always(), body: Vec::new() }]));
    }

    /// Adds the loop or labeled block whose body `read` reads.
    fn looped(&mut self, label: Option<&Label>, rounds: Rounds, read: impl FnOnce(&mut Self)) {
        let id = self.loops.len();
        self.loops.push(Around { label: label.map(|label| label.name.ident.to_string()), rounds });
        let body = self.gather(read);
        self.loops.pop();
        // Nothing after an empty `loop {}` runs.
        if (!body.is_empty() || rounds == Rounds::Endless) && !matches!(rounds, Rounds::Written { count: 0, .. }) {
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
        let written = text(ui);
        let Some(Value { id, field, assigned, .. }) = self.named(path).map(|binding| &binding.value) else {
            return Some(Place { uis: vec![Target::always((written, 0))], source });
        };
        // The fields below the local, without its name.
        let suffix = written.strip_prefix(text(path).as_str()).unwrap_or(&written);
        let below = |(whole, binding): &Spot| (format!("{whole}{suffix}"), *binding);
        let own = Target::always(field.as_ref().map_or_else(|| (suffix.to_owned(), *id), below));
        let others = assigned.iter().map(|target| Target { spot: below(&target.spot), when: target.when.clone() });
        Some(Place { uis: std::iter::once(own).chain(others).collect(), source })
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
        if let Some(binding) = self.names.last_mut() {
            binding.mutable = pat.mutability.is_some();
        }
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
            let Sides { holds, fails } = matched(&init.expr, &local.pat, &self.names);
            self.branch(vec![Way { when: fails, body }, Way { when: holds, body: Vec::new() }]);
        }
        let pat = match &local.pat {
            Pat::Type(typed) => &*typed.pat,
            pat => pat,
        };
        match pat {
            Pat::Ident(name) if name.subpat.is_none() => {
                let dialog = self.built(&init.expr);
                let mutable = name.mutability.is_some();
                let fixed = !mutable && fixed(&init.expr, &self.names);
                let name = name.ident.to_string();
                let value = self.value_of(&name, &init.expr, false);
                self.names.push(Binding { name, dialog, value, fixed, mutable });
            }
            pat if self.in_written_rounds() => {
                let outer = self.names.len();
                self.visit_pat(pat);
                for binding in self.names.iter_mut().skip(outer) {
                    binding.value.in_rounds = true;
                }
            }
            pat => self.bind_to(&subject(&init.expr, &self.names), pat),
        }
    }

    /// `dialog = dialog.id_salt(..)`: the dialog counts as one with an id from there on, also where the way is not taken.
    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        visit::visit_expr_assign(self, assign);
        let Expr::Path(path) = &*assign.left else { return };
        let Some(name) = path.path.get_ident().map(ToString::to_string) else { return };
        let dialog = self.built(&assign.right);
        let value = self.value_of(&name, &assign.right, true);
        if let Some(binding) = self.names.iter_mut().rev().find(|binding| name == binding.name) {
            binding.dialog = dialog;
            binding.value = value;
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
        let left = match binary.op {
            BinOp::And(_) => Some(sides(&binary.left, &self.names)),
            BinOp::Or(_) => Some(sides(&binary.left, &self.names).not()),
            _ => None,
        };
        self.visit_expr(&binary.left);
        let body = self.gather(|reader| reader.visit_expr(&binary.right));
        if let Some(Sides { holds, fails }) = left {
            self.branch(vec![Way { when: holds, body }, Way { when: fails, body: Vec::new() }]);
        } else {
            self.nodes.extend(body);
        }
    }

    fn visit_expr_if(&mut self, branch: &'ast ExprIf) {
        let Sides { holds, fails } = sides(&branch.cond, &self.names);
        let then = self.scoped(|reader| {
            reader.visit_expr(&branch.cond);
            reader.gather_in(&holds, |reader| reader.visit_block(&branch.then_branch))
        });
        let other = self.gather_in(&fails, |reader| {
            if let Some((_, other)) = &branch.else_branch {
                reader.visit_expr(other);
            }
        });
        self.branch(vec![Way { when: holds, body: then }, Way { when: fails, body: other }]);
    }

    fn visit_expr_let(&mut self, bound: &'ast ExprLet) {
        self.visit_expr(&bound.expr);
        self.bind_to(&subject(&bound.expr, &self.names), &bound.pat);
    }

    fn visit_expr_match(&mut self, looked: &'ast ExprMatch) {
        self.visit_expr(&looked.expr);
        let subject = subject(&looked.expr, &self.names);
        // The cases in which none of the arms before is taken.
        let mut passed: Vec<Case> = vec![Vec::new()];
        let mut ways = Vec::new();
        for arm in &looked.arms {
            let mut fits = matched(&looked.expr, &arm.pat, &self.names);
            let way = self.scoped(|reader| {
                reader.bind_to(&subject, &arm.pat);
                if let Some((_, guard)) = &arm.guard {
                    // With too many cases, the guard says nothing.
                    let with_guard = fits.and(&sides(guard, &reader.names));
                    fits = with_guard.unwrap_or_else(|| Sides { holds: std::mem::take(&mut fits.holds), fails: vec![Vec::new()] });
                }
                let when = cross(&passed, &fits.holds).unwrap_or_else(|| fits.holds.clone());
                let body = reader.gather_in(&when, |reader| {
                    if let Some((_, guard)) = &arm.guard {
                        reader.visit_expr(guard);
                    }
                    reader.visit_expr(&arm.body);
                });
                Way { when, body }
            });
            ways.push(way);
            if let Some(rest) = cross(&passed, &fits.fails) {
                passed = rest;
            }
        }
        self.branch(ways);
    }

    fn visit_expr_for_loop(&mut self, looped: &'ast ExprForLoop) {
        self.visit_expr(&looped.expr);
        let (rounds, fixed) = match plain(&looped.expr) {
            Expr::Array(written) => (Rounds::Written { count: written.elems.len(), first: self.bound + 1 }, fixed(&looped.expr, &self.names)),
            // `for _ in [(); 3]`
            Expr::Repeat(repeated) => match written_number(&repeated.len) {
                Some(count) => (Rounds::Written { count, first: self.bound + 1 }, fixed(&repeated.expr, &self.names)),
                None => (Rounds::Any, false),
            },
            _ => (Rounds::Any, false),
        };
        self.scoped(|reader| {
            let outer = reader.names.len();
            reader.visit_pat(&looped.pat);
            for binding in reader.names.iter_mut().skip(outer) {
                binding.value.in_rounds = true;
                binding.fixed = fixed && !binding.mutable;
            }
            reader.looped(looped.label.as_ref(), rounds, |reader| reader.visit_block(&looped.body));
        });
    }

    /// `while asks(ui) { .. }` is `loop { if !asks(ui) { break; } .. }`: the condition runs once also without a round.
    fn visit_expr_while(&mut self, looped: &'ast ExprWhile) {
        let id = self.loops.len();
        let mut asks = false;
        self.scoped(|reader| {
            reader.looped(looped.label.as_ref(), Rounds::Any, |reader| {
                let asked = reader.gather(|reader| reader.visit_expr(&looped.cond));
                asks = !asked.is_empty();
                if asks {
                    reader.nodes.extend(asked);
                    reader.may_leave(id);
                }
                reader.visit_block(&looped.body);
            });
        });
        if asks && let Some(Node::Loop { rounds, .. }) = self.nodes.last_mut() {
            *rounds = Rounds::Endless;
        }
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
        } else if !called.path.segments.last().is_some_and(|last| is_quoting(&last.ident)) {
            // `select! { .. => break, .. }` can leave the loop.
            let mut labels = BTreeSet::new();
            breaks_in(called.tokens.clone(), false, &mut labels);
            let left: BTreeSet<_> = labels.iter().filter_map(|label| self.target(label.as_ref())).collect();
            for id in left {
                self.may_leave(id);
            }
        }
    }
}

/// The part of the head of a loop that [`breaks_in`] is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopHead {
    None,
    /// The pattern of a `for` or of a `let` in a `while`. Braces in it hold the fields of a struct.
    Pattern,
    /// What comes after it, up to the braces of the body.
    Value,
}

/// Adds the label of each `break` in the tokens of a macro, `None` for one without a label. `in_loop`: a loop of the macro is
/// around them, which one without a label leaves. The tokens that a macro in them only quotes run nothing.
fn breaks_in(tokens: TokenStream, in_loop: bool, labels: &mut BTreeSet<Option<Lifetime>>) {
    let mut tokens = tokens.into_iter().peekable();
    let mut head = LoopHead::None;
    // The token before is the first part of an operator such as `==` or `..=`.
    let mut joint = false;
    while let Some(token) = tokens.next() {
        let after_joint = std::mem::replace(&mut joint, matches!(&token, TokenTree::Punct(mark) if mark.spacing() == Spacing::Joint));
        match token {
            TokenTree::Group(group) => {
                let body = head == LoopHead::Value && group.delimiter() == Delimiter::Brace;
                if body {
                    head = LoopHead::None;
                }
                breaks_in(group.stream(), in_loop || body, labels);
            }
            TokenTree::Punct(mark) if mark.as_char() == '=' && !after_joint && !joint && head == LoopHead::Pattern => head = LoopHead::Value,
            TokenTree::Ident(word) if is_quoting(&word) => {
                if tokens.next_if(|next| matches!(next, TokenTree::Punct(mark) if mark.as_char() == '!')).is_some() {
                    tokens.next_if(|next| matches!(next, TokenTree::Group(_)));
                }
            }
            TokenTree::Ident(word) if word == "for" => head = LoopHead::Pattern,
            TokenTree::Ident(word) if word == "loop" || word == "while" => head = LoopHead::Value,
            TokenTree::Ident(word) if word == "let" && head == LoopHead::Value => head = LoopHead::Pattern,
            TokenTree::Ident(word) if word == "in" && head == LoopHead::Pattern => head = LoopHead::Value,
            TokenTree::Ident(word) if word == "break" => {
                let quote = tokens.next_if(|next| matches!(next, TokenTree::Punct(mark) if mark.as_char() == '\''));
                let name = quote.and_then(|quote| match tokens.next() {
                    Some(TokenTree::Ident(name)) => Some(Lifetime { apostrophe: quote.span(), ident: name }),
                    _ => None,
                });
                if name.is_some() || !in_loop {
                    labels.insert(name);
                }
            }
            _ => {}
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
/// Each of `around` has a case that holds on the way to `body`.
fn judge<'n>(body: &'n [Node], before: &mut Vec<&'n [Node]>, around: &mut Vec<&'n [Case]>, shifted: &mut Vec<Span>) {
    for (at, node) in body.iter().enumerate() {
        before.push(&body[..at]);
        match node {
            Node::Show(shown) => {
                let mut tally = Tally { place: &shown.place, counts: Vec::new(), varies: false, left: STEPS, deeper: DEPTH };
                tally.assume(around, before, &mut Vec::new());
                if tally.varies {
                    shifted.push(shown.at);
                }
            }
            Node::Branch(ways) => {
                for way in ways {
                    around.push(&way.when);
                    judge(&way.body, before, around, shifted);
                    around.pop();
                }
            }
            Node::Loop { body, .. } => judge(body, before, around, shifted),
            Node::Jump(_) => {}
        }
        before.pop();
    }
}

/// The nodes a [`Tally`] follows for one dialog. A dialog that needs more is not reported.
const STEPS: usize = 10_000;

/// The branches and loops a [`Tally`] follows on one way. A dialog behind more is not reported.
const DEPTH: usize = 256;

/// The builds a [`Tally`] compares. A dialog whose count depends on more is not reported.
const BUILDS: usize = 256;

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
    round: Option<Round<'n>>,
    next: Option<&'n Rest<'n>>,
}

/// A round of the [`Node::Loop`] with this id and body, entered where `start` dialogs were shown.
#[derive(Clone, Copy)]
struct Round<'n> {
    id: usize,
    rounds: Rounds,
    body: &'n [Node],
    /// The number of rounds before this one, in a loop over an array.
    at: usize,
    start: usize,
    /// A `break` left the loop.
    left: bool,
}

impl Round<'_> {
    /// The round after this one, in a loop over an array that has one.
    fn again(self) -> Option<Self> {
        let more = matches!(self.rounds, Rounds::Written { count, .. } if self.at + 1 < count);
        (more && !self.left).then_some(Self { at: self.at + 1, ..self })
    }

    /// The count after the loop, where its last round ends at `sum`. `None` for a round of an open loop that shows
    /// nothing and is not left: it adds no count to the ways that leave the loop. Nothing leaves a `loop` without a `break`.
    fn total(self, sum: usize) -> Option<usize> {
        if self.left || !matches!(self.rounds, Rounds::Any | Rounds::Endless) {
            return Some(sum);
        }
        if self.rounds == Rounds::Endless && !breaks(self.body, self.id) {
            return None;
        }
        // Another round shows more.
        (sum > self.start).then_some(sum.saturating_add(1))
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

    /// The rounds of loops over arrays around what is left, as [`Fact::in_rounds`] takes them.
    fn rounds(&self) -> Vec<(usize, usize)> {
        std::iter::successors(Some(self), |rest| rest.next)
            .filter_map(|rest| match rest.round? {
                Round { rounds: Rounds::Written { first, .. }, at, .. } => Some((first, at)),
                _ => None,
            })
            .collect()
    }
}

impl Tally<'_> {
    /// Follows the bodies in `before` in each case that `around` allows, given from the outermost in.
    fn assume(&mut self, around: &[&[Case]], before: &[&[Node]], known: &mut Vec<Fact>) {
        let Some((when, inner)) = around.split_first() else {
            self.start(before, None, known);
            return;
        };
        for facts in *when {
            if self.varies || self.left == 0 {
                return;
            }
            self.left -= 1;
            let taken = taken(facts, known);
            if taken == Some(false) {
                continue;
            }
            let outer = known.len();
            known.extend(facts.iter().cloned());
            self.assume(inner, before, known);
            known.truncate(outer);
            if taken == Some(true) {
                break;
            }
        }
    }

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
                    if let Some(again) = round.again() {
                        rest = Rest { nodes: again.body, round: Some(again), ..rest };
                        continue;
                    }
                    let Some(total) = round.total(sum) else { return };
                    sum = total;
                }
                rest = *next;
                continue;
            };
            rest.nodes = nodes;
            match node {
                Node::Show(shown) => sum = sum.saturating_add(usize::from(shown.place.meets(self.place, known))),
                Node::Branch(ways) if self.matters(node) => {
                    self.fork(ways, rest, sum, known);
                    return;
                }
                Node::Loop { id, rounds, body } if self.matters(node) => {
                    if *rounds == Rounds::Any {
                        self.enter(rest, sum, known);
                    }
                    let round = Some(Round { id: *id, rounds: *rounds, body, at: 0, start: sum, left: false });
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
        let rounds = after.rounds();
        for (body, facts) in ways.iter().flat_map(|way| way.when.iter().map(move |facts| (&way.body, facts))) {
            let facts: Case = facts.iter().map(|fact| fact.in_rounds(&rounds)).collect();
            let taken = taken(&facts, known);
            if taken == Some(false) {
                continue;
            }
            let outer = known.len();
            known.extend(facts);
            self.enter(Rest { nodes: body, round: None, next: Some(&after) }, sum, known);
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
        if self.counts.len() > BUILDS {
            self.left = 0;
        }
    }

    /// Whether `node` can change the count, or whether the dialog is reached.
    fn matters(&self, node: &Node) -> bool {
        match node {
            Node::Branch(ways) => ways.iter().any(|way| way.body.iter().any(|node| self.matters(node))),
            Node::Jump(_) => true,
            Node::Show(_) => self.shows(node),
            Node::Loop { id, rounds, body } => {
                self.shows(node) || body.iter().any(|node| leaves(node, *id)) || *rounds == Rounds::Endless && !breaks(body, *id)
            }
        }
    }

    /// Whether `node` shows a dialog of the place on some way.
    fn shows(&self, node: &Node) -> bool {
        match node {
            Node::Show(shown) => shown.place.meets(self.place, &[]),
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

/// Whether a `break` in `body` leaves the [`Node::Loop`] with `id`.
fn breaks(body: &[Node], id: usize) -> bool {
    body.iter().any(|node| match node {
        Node::Show(_) => false,
        Node::Branch(ways) => ways.iter().any(|way| breaks(&way.body, id)),
        Node::Loop { body, .. } => breaks(body, id),
        Node::Jump(jump) => matches!(jump, Jump::Break(to) if *to == id),
    })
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

/// Whether `fact` is true where `known` holds.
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

/// Values that refer to names bound in a loop round may coincide with any value.
fn overlap(one: &[String], other: &[String]) -> bool {
    one.iter().any(|one| other.iter().any(|other| one.contains(IN_ROUND) || other.contains(IN_ROUND) || covers(one, other) || covers(other, one)))
}

/// The cases in which `cond` is true, and those in which it is false. `names` are the ones bound around `cond`.
fn sides(cond: &Expr, names: &[Binding]) -> Sides {
    let of_parts = match cond {
        Expr::Paren(inner) => return sides(&inner.expr, names),
        Expr::Unary(not) if matches!(not.op, UnOp::Not(_)) => return sides(&not.expr, names).not(),
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => sides(&both.left, names).and(&sides(&both.right, &after(&both.left, names))),
        Expr::Binary(either) if matches!(either.op, BinOp::Or(_)) => {
            // `a || b` is false where `!a && !b`.
            sides(&either.left, names).not().and(&sides(&either.right, names).not()).map(Sides::not)
        }
        Expr::MethodCall(call) if call.method == "is_some_and" || call.method == "is_ok_and" => {
            let value = if call.method == "is_some_and" { "Some" } else { "Ok" };
            Sides::of(Fact::new(subject(&call.receiver, names), value, true)).and(&Sides::of(opaque(cond, names)))
        }
        Expr::Macro(called) if called.mac.path.is_ident("matches") => match called.mac.parse_body_with(matches_input) {
            Ok((looked, pat, guard)) => {
                let fits = matched(&looked, &pat, names);
                match guard {
                    Some(guard) => fits.and(&sides(&guard, &with(names, &subject(&looked, names), &pat))),
                    None => Some(fits),
                }
            }
            Err(_) => None,
        },
        Expr::Let(bound) => Some(matched(&bound.expr, &bound.pat, names)),
        cond => match told(cond) {
            Some((asked, true)) => return sides(asked, names),
            Some((asked, false)) => return sides(asked, names).not(),
            None => Some(Sides::of(fact(cond, names))),
        },
    };
    of_parts.unwrap_or_else(|| Sides::of(opaque(cond, names)))
}

/// The names bound in a pattern.
#[derive(Default)]
struct Bound(Vec<String>);

impl<'ast> Visit<'ast> for Bound {
    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        self.0.push(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

/// `names`, and those that `pat` binds where it matches `subject`.
fn with(names: &[Binding], subject: &str, pat: &Pat) -> Vec<Binding> {
    let mut bound = Bound::default();
    bound.visit_pat(pat);
    let value = Value { origin: Some(origin(subject, &told_apart(pat))), ..Value::default() };
    let bound = bound.0.into_iter().map(|name| Binding { name, value: value.clone(), ..Binding::default() });
    names.iter().cloned().chain(bound).collect()
}

/// Writes the names in a pattern without `ref` and `mut`, which bind the same value.
struct Plain;

impl VisitMut for Plain {
    fn visit_pat_ident_mut(&mut self, pat: &mut PatIdent) {
        (pat.by_ref, pat.mutability) = (None, None);
        visit_mut::visit_pat_ident_mut(self, pat);
    }
}

/// The text of `pat` for the [`origin`] of its names.
fn told_apart(pat: &Pat) -> String {
    let mut pat = pat.clone();
    Plain.visit_pat_mut(&mut pat);
    text(&pat)
}

/// Whether the code in `tokens` has the word `name`, other than as the name of a field or a method.
fn mentions(tokens: TokenStream, name: &str) -> bool {
    let mut field = false;
    tokens.into_iter().any(|token| {
        let found = match &token {
            TokenTree::Group(group) => mentions(group.stream(), name),
            TokenTree::Ident(word) => !field && word == name,
            _ => false,
        };
        field = matches!(&token, TokenTree::Punct(dot) if dot.as_char() == '.');
        found
    })
}

/// The names in the code that runs where `cond` is true: `names`, and those that its `let`s bind.
fn after<'n>(cond: &Expr, names: &'n [Binding]) -> Cow<'n, [Binding]> {
    match cond {
        Expr::Let(bound) => Cow::Owned(with(names, &subject(&bound.expr, names), &bound.pat)),
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
            let left = after(&both.left, names);
            let right = match after(&both.right, &left) {
                Cow::Owned(all) => Some(all),
                Cow::Borrowed(_) => None,
            };
            right.map_or(left, Cow::Owned)
        }
        _ => Cow::Borrowed(names),
    }
}

/// Tells the names that a pattern with the text `pat` binds from others with the same spelling, by what they are a part of.
/// The names in `subject` that a round binds follow, so that these are other ones in the next round too.
fn origin(subject: &str, pat: &str) -> String {
    let mut hasher = DefaultHasher::new();
    (subject, pat).hash(&mut hasher);
    let mut out = format!(" ={:x}", hasher.finish());
    let digits = |part: &str| part.chars().take_while(char::is_ascii_digit).collect::<String>();
    for id in subject.split(IN_ROUND).skip(1).map(digits).collect::<BTreeSet<_>>() {
        out.push_str(&format!(" {IN_ROUND}{id}"));
    }
    out
}

/// The cases in which `looked` matches `pat`, and those in which it does not.
fn matched(looked: &Expr, pat: &Pat, names: &[Binding]) -> Sides {
    match pattern(&subject(looked, names), pat) {
        // `true` and `false` ask for the condition itself.
        Some(fact) if fact.values == [TRUE] => {
            let asked = sides(plain(looked), names);
            if fact.holds { asked } else { asked.not() }
        }
        Some(fact) => Sides::of(fact),
        None => Sides { holds: vec![Vec::new()], fails: Vec::new() },
    }
}

/// The condition that `cond` compares with `true` or `false`, and whether `cond` asks for it to hold.
fn told(cond: &Expr) -> Option<(&Expr, bool)> {
    let Expr::Binary(compared) = cond else { return None };
    let equal = match compared.op {
        BinOp::Eq(_) => true,
        BinOp::Ne(_) => false,
        _ => return None,
    };
    let value = |expr: &Expr| match plain(expr) {
        Expr::Lit(ExprLit { lit: Lit::Bool(value), .. }) => Some(value.value),
        _ => None,
    };
    let (asked, value) = match value(&compared.right) {
        Some(value) => (&compared.left, value),
        None => (&compared.right, value(&compared.left)?),
    };
    Some((plain(asked), value == equal))
}

/// A condition without parts as a [`Fact`]: a comparison names its subject.
fn fact(cond: &Expr, names: &[Binding]) -> Fact {
    let compared = |compared: &ExprBinary| {
        let (left, right) = (plain(&compared.left), plain(&compared.right));
        // `PICK == Some(row)` goes by `row`, although the build decides `PICK`.
        let by_right = fixed(left, names) && matches!(right, Expr::Call(call) if !call.args.iter().all(|arg| fixed(arg, names)));
        let (looked, value) = if fixed(right, names) || builds_value(right) && !by_right {
            (left, right)
        } else if fixed(left, &[]) || matches!(left, Expr::Call(call) if builds_value(left) && call.args.iter().all(|arg| fixed(arg, names))) {
            // `Tab::One == state.tab` looks at `state.tab`, and `Some(3) == state.row` at `state.row`.
            (right, left)
        } else {
            // Another value can be equal to the one that `state.tab` is compared with elsewhere.
            let mut both = [named_text(left, names), named_text(right, names)];
            both.sort();
            return Fact::new(both.join(" == "), TRUE, true);
        };
        Fact::one_of(subject(looked, names), vec![named_text(value, names)])
    };
    let has = |call: &ExprMethodCall, value, holds| Fact::new(subject(&call.receiver, names), value, holds);
    match cond {
        Expr::Binary(equal) if matches!(equal.op, BinOp::Eq(_)) => compared(equal),
        Expr::Binary(differs) if matches!(differs.op, BinOp::Ne(_)) => compared(differs).not(),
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

/// Whether `expr` is made of names, fields and literals alone, so that the same text gives the same value again.
fn only_reads(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(_) | Expr::Path(_) => true,
        Expr::Paren(inner) => only_reads(&inner.expr),
        Expr::Reference(inner) => only_reads(&inner.expr),
        Expr::Unary(inner) => only_reads(&inner.expr),
        Expr::Field(inner) => only_reads(&inner.base),
        Expr::Binary(both) => only_reads(&both.left) && only_reads(&both.right),
        _ => false,
    }
}

fn written_number(expr: &Expr) -> Option<usize> {
    match plain(expr) {
        Expr::Lit(ExprLit { lit: Lit::Int(number), .. }) => number.base10_parse().ok(),
        _ => None,
    }
}

/// Whether `expr` is a variant or a struct with fields, such as `Some(id)`.
fn builds_value(expr: &Expr) -> bool {
    let path = match expr {
        Expr::Call(call) => match &*call.func {
            Expr::Path(path) => &path.path,
            _ => return false,
        },
        Expr::Struct(value) => &value.path,
        _ => return false,
    };
    path.segments.last().is_some_and(|last| last.ident.to_string().starts_with(char::is_uppercase))
}

/// Whether the build decides the value of `expr`: it is made of literals, `cfg!(..)`, constants and variants, which start
/// with a capital, and names whose value is made of those.
fn fixed(expr: &Expr, names: &[Binding]) -> bool {
    match expr {
        Expr::Lit(_) => true,
        Expr::Paren(inner) => fixed(&inner.expr, names),
        Expr::Reference(inner) => inner.mutability.is_none() && fixed(&inner.expr, names),
        Expr::Unary(inner) => fixed(&inner.expr, names),
        Expr::Field(inner) => fixed(&inner.base, names),
        Expr::Binary(both) => fixed(&both.left, names) && fixed(&both.right, names),
        Expr::Tuple(all) => all.elems.iter().all(|one| fixed(one, names)),
        Expr::Array(all) => all.elems.iter().all(|one| fixed(one, names)),
        Expr::Macro(called) => called.mac.path.is_ident("cfg"),
        Expr::Path(path) => match path.path.get_ident().and_then(|name| names.iter().rev().find(|binding| name == &binding.name)) {
            Some(binding) => binding.fixed,
            None => path.path.segments.last().is_some_and(|last| last.ident.to_string().starts_with(char::is_uppercase)),
        },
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

/// The expression a condition looks at, without the calls that only borrow it.
fn subject(expr: &Expr, names: &[Binding]) -> String {
    let mut expr = plain(expr);
    while let Expr::MethodCall(call) = expr
        && ["as_ref", "as_mut", "as_deref", "as_deref_mut"].iter().any(|borrow| call.method == borrow)
    {
        expr = plain(&call.receiver);
    }
    let text = named_text(expr, names);
    if fixed(expr, names) { format!("{BUILD}{text}") } else { text }
}

/// The text of `expr`, the [`origin`]s of the names in it, and the ids of those that have another value in each round.
fn named_text(expr: &Expr, names: &[Binding]) -> String {
    let mut out = text(expr);
    if names.iter().any(|binding| binding.value.in_rounds || binding.value.origin.is_some()) {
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
                if let Some(binding) = names.iter().rev().find(|binding| name == &binding.name) {
                    match &binding.value.origin {
                        Some(origin) => out.push_str(origin),
                        None if binding.value.in_rounds => out.push_str(&format!(" {IN_ROUND}{}", binding.value.id)),
                        None => {}
                    }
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
