//! `test/wheel-focus`: a wheel turned over one number field while another one still has the focus.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use proc_macro2::Span;
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, FnArg, Item, Lit, Macro, Member, Pat, Signature, Stmt, Token, Type};

use super::{WHEEL_FOCUS, Words, evaluated_macro_args, finding, peel};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// The functions of a file by name, and what its test code does with the wheel.
pub(super) struct WheelFocus {
    helpers: HashMap<String, Rc<Helper>>,
    turns: Vec<Turn>,
    /// The turns that were still pending at the end of a function, with its name.
    left: Vec<(String, Turn)>,
    /// Those of them that a caller of the function took over.
    taken: Vec<(String, Turn)>,
    /// The labels that the file's tests type a number into or read one from.
    fields: HashSet<String>,
    /// Whether a function of the file sets `pointer_scoped_field_wheel(..)`, with which the wheel goes by the pointer.
    by_pointer: bool,
}

/// A wheel turned over the control `over` while the field `focused` has the focus.
#[derive(Clone)]
struct Turn {
    focused: String,
    over: String,
    span: Span,
    /// The local or field that holds the fixture, and whether the function built that fixture itself.
    host: Option<String>,
    built: bool,
    /// In a [`Helper`], the parameter that holds the fixture.
    from: Option<usize>,
    /// Whether the focus moved to another control since, after which only a checked [`Read`] counts.
    moved: bool,
}

impl PartialEq for Turn {
    fn eq(&self, other: &Self) -> bool {
        self.focused == other.focused && self.over == other.over && self.span.start() == other.span.start()
    }
}

impl Turn {
    /// Whether `other` is this turn on the same fixture.
    fn same(&self, other: &Self) -> bool {
        self == other && self.host == other.host
    }
}

/// A control, as a test finds it.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Control {
    Label(String),
    /// What a helper function takes as this argument, a receiver not counted.
    Param(usize),
}

/// A mention of a control that can read it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Read {
    control: Control,
    /// Whether it is in `number(..)` or an assertion.
    checked: bool,
    /// The parameter that holds the fixture of the control, when the function read it through one.
    from: Option<usize>,
}

/// A parameter that is a reference, such as a fixture.
#[derive(Clone, PartialEq)]
struct Taken {
    index: usize,
    mutable: bool,
    /// The type behind the reference.
    ty: String,
}

impl Taken {
    /// Whether the two hold different fixtures: they have the same type, and nothing else borrows what a `&mut` borrows.
    fn excludes(&self, other: &Self) -> bool {
        self.index != other.index && (self.mutable || other.mutable) && self.ty == other.ty
    }
}

/// The fixture that a read is about, as the code knew it then. The name can mean another one later.
#[derive(Clone, PartialEq)]
struct Source {
    host: String,
    /// Whether the code built it, and whether it did so apart from every other fixture; see [`Bound::Built`].
    built: bool,
    apart: bool,
    /// The parameter that holds it.
    param: Option<Taken>,
}

impl Source {
    fn index(&self) -> Option<usize> {
        self.param.as_ref().map(|param| param.index)
    }
}

/// A wheel that a function turns before it moves the focus.
#[derive(Clone, PartialEq)]
struct Wheel {
    /// The parameter that holds the fixture it goes to.
    from: Option<usize>,
    /// The control under the pointer, or `None` for where the pointer was.
    over: Option<Control>,
    /// Whether the function lets go of the held modifiers before it.
    lets_go: bool,
    /// What the function reads after it.
    reads: HashSet<Read>,
}

/// What a call of a function or closure leaves behind.
#[derive(Default, PartialEq)]
struct Helper {
    /// The fixture it leaves so, by the name it has in the body, and the parameter that holds it.
    host: Option<String>,
    from: Option<usize>,
    /// Whether it can move the focus.
    moves_focus: bool,
    /// What it leaves focused, and whether it typed there.
    focus: Option<(Control, bool)>,
    /// Whether the body holds a number that it typed there.
    number: bool,
    /// Whether it moves the pointer, and where it leaves it.
    moves_pointer: bool,
    pointer: Option<Control>,
    /// The wheels it turns before it moves the focus.
    wheels: Vec<Wheel>,
    /// What it reads that can tell its caller about a wheel turned before the call.
    reads: HashSet<Read>,
    /// The controls it types into.
    typed: HashSet<Control>,
    /// The arguments that it takes only to click or point there, or to type.
    aimed: HashSet<usize>,
    /// The arguments that it only looks up in the fixture of one parameter, with that parameter.
    looked_up: HashMap<usize, usize>,
    /// Whether it only finds a control or a place, and reads no value: `fn spot(h: &Rig, label: &str) -> Pos2`.
    places: bool,
    /// The control that it finds then, which need not be the one whose label it takes. `None` when its body does not tell.
    found: Option<Control>,
    /// Whether its value is one that a control showed: `fn digits(h: &Rig) -> String`.
    shows: bool,
    /// Whether it leaves Alt, Control or Command held, when it changes the held modifiers.
    held: Option<bool>,
    /// The turns whose focused field it does not read, without their fixture. Its caller can still read the field.
    pending: Vec<Turn>,
    /// Whether it, or a function it calls, sets `pointer_scoped_field_wheel(..)`.
    by_pointer: bool,
    /// The values that the code around a closure saved and that the closure checks.
    checks: Vec<Saved>,
}

impl Helper {
    /// What holds after a call that runs this function or `other` of the same name.
    fn either(&self, other: &Self) -> Self {
        let mut pending = self.pending.clone();
        pending.extend(other.pending.iter().filter(|turn| !self.pending.contains(turn)).cloned());
        Self {
            moves_focus: true,
            moves_pointer: true,
            reads: self.reads.union(&other.reads).cloned().collect(),
            aimed: self.aimed.intersection(&other.aimed).copied().collect(),
            places: self.places && other.places,
            found: self.found.clone().filter(|found| other.found.as_ref() == Some(found)),
            shows: self.shows && other.shows,
            held: (self.held == Some(true) || other.held == Some(true)).then_some(true),
            pending,
            by_pointer: self.by_pointer || other.by_pointer,
            ..Self::default()
        }
    }
}

/// What controls showed at one point of a body. It says nothing of a later turn.
#[derive(Clone, Default, PartialEq)]
struct Saved {
    /// The turns before it whose focused field it shows.
    turns: Vec<Turn>,
    /// The controls that an assertion on it checks for the caller of the body.
    reads: Vec<SavedRead>,
    /// In a closure, what the code around the closure saved, which an assertion on it checks for that code.
    around: Vec<Saved>,
}

#[derive(Clone, PartialEq)]
struct SavedRead {
    control: Control,
    /// The fixture that it is in.
    source: Option<Source>,
    /// How many wheels the body had turned, and whether they went to a fixture.
    wheels: usize,
    hosted: bool,
}

/// A name in scope.
#[derive(Clone)]
enum Bound {
    /// A control, with the fixture that the code found it in.
    Control(Control, Option<Source>),
    /// In a closure, a parameter of the code around it, by the name it has there.
    Outer(String),
    Saved(Saved),
    /// A closure, with the saved values that it checks as the code that names it knows them.
    Closure(Rc<Helper>, Vec<Saved>),
    /// A reference that the function takes.
    Taken(Taken),
    /// Another `&mut` reference.
    Mutable,
    /// A value made without a fixture that the code drove before, such as a new fixture.
    Built {
        /// Whether its value names no local that can hold a fixture or a part of one, so it shows nothing of another one.
        apart: bool,
    },
    Other,
}

impl WheelFocus {
    pub(super) fn of(tree: &syn::File) -> Self {
        /// Enough for a helper that calls a helper, and so on.
        const ROUNDS: usize = 5;
        #[derive(Default)]
        struct Functions<'t>(Vec<(&'t Signature, &'t Block)>);
        impl<'ast> Visit<'ast> for Functions<'ast> {
            fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
                self.0.push((&f.sig, &f.block));
                visit::visit_item_fn(self, f);
            }

            fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
                self.0.push((&f.sig, &f.block));
                visit::visit_impl_item_fn(self, f);
            }
        }
        let mut functions = Functions::default();
        functions.visit_file(tree);
        let mut helpers = HashMap::new();
        for _ in 0..ROUNDS {
            let mut next: HashMap<String, Rc<Helper>> = HashMap::new();
            for (sig, block) in &functions.0 {
                let mut body = Body::new(&helpers, params(sig));
                body.visit_block(block);
                let (places, found, shows) = body.answer(block);
                let helper = Rc::new(Helper { places, found, shows, ..body.helper() });
                next.entry(sig.ident.to_string())
                    .and_modify(|known| {
                        // A call does not tell which one of two functions with the same name it runs.
                        if *known != helper {
                            *known = Rc::new(known.either(&helper));
                        }
                    })
                    .or_insert(helper);
            }
            let settled = next == helpers;
            helpers = next;
            if settled {
                break;
            }
        }
        let by_pointer = helpers.values().any(|helper| helper.by_pointer);
        Self { helpers, turns: Vec::new(), left: Vec::new(), taken: Vec::new(), fields: HashSet::new(), by_pointer }
    }

    /// Reads one function of test code.
    pub(super) fn function(&mut self, sig: &Signature, block: &Block) {
        let mut body = Body::new(&self.helpers, params(sig));
        body.visit_block(block);
        body.report_unrun();
        let name = sig.ident.to_string();
        let Body { turns, fields, pending, taken, by_pointer, .. } = body;
        self.fields.extend(fields);
        self.taken.extend(taken.into_iter().filter(|(from, _)| *from != name));
        if !by_pointer {
            self.turns.extend(turns);
            self.left.extend(pending.into_iter().map(|turn| (name.clone(), turn)));
        }
    }

    pub(super) fn findings(self) -> Vec<Finding> {
        let Self { turns, left, taken, fields, by_pointer, .. } = self;
        let left = left.into_iter().filter(|turn| !taken.contains(turn)).map(|(_, turn)| turn);
        let turned = turns.into_iter().chain(left);
        // A fixture that a function takes can be one that sends the wheel by the pointer.
        let turned = turned.filter(|turn| turn.built || !by_pointer);
        // A text field does not take the wheel.
        let turned = turned.filter(|turn| fields.contains(&turn.focused) && fields.contains(&turn.over));
        turned
            .map(|Turn { focused, over, span, .. }| {
                finding(
                    WHEEL_FOCUS,
                    span,
                    format!(
                        "{focused:?} still has the focus, and a focused number field takes the wheel wherever the pointer is, so {over:?} \
                         does not step; click {over:?} before the wheel"
                    ),
                )
            })
            .collect()
    }
}

/// The names of a function's parameters, with the ones that can be a control or its label.
fn params(sig: &Signature) -> Vec<(String, Bound)> {
    let typed = sig.inputs.iter().filter_map(|arg| match arg {
        FnArg::Typed(arg) => Some((&*arg.pat, &*arg.ty)),
        FnArg::Receiver(_) => None,
    });
    typed.enumerate().map(|(i, (pat, ty))| param(i, pat, Some(ty))).collect()
}

fn param(i: usize, pat: &Pat, ty: Option<&Type>) -> (String, Bound) {
    let is_control = |ty: &Type| {
        let words = Words::of(ty.to_token_stream());
        ["str", "String", "Target", "Pos2", "Rect"].iter().any(|name| words.has(name))
    };
    let bound = match ty {
        Some(Type::Reference(r)) if r.mutability.is_some() || !is_control(&r.elem) => {
            Bound::Taken(Taken { index: i, mutable: r.mutability.is_some(), ty: r.elem.to_token_stream().to_string() })
        }
        Some(ty) if !is_control(ty) => Bound::Other,
        _ => Bound::Control(Control::Param(i), None),
    };
    (bound_name(pat).unwrap_or_default(), bound)
}

/// The focus and the pointer of the fixture that the test drove last, at one point of a function.
#[derive(Clone, Default)]
struct State {
    /// The local or field that holds the fixture: `h` in `h.fixture.click(..)`.
    host: Option<String>,
    /// The parameter that holds it.
    from: Option<usize>,
    focus: Option<Control>,
    /// Whether the test typed into the focused control, which makes it a field, and whether that was a number.
    typed: bool,
    number: bool,
    pointer: Option<Control>,
    /// Whether the fixture can hold Alt, Control or Command, with which the wheel goes to the view under the pointer.
    held: bool,
}

impl State {
    /// What holds after either one of two branches.
    fn merge(self, other: Self) -> Self {
        let held = self.held || other.held;
        if self.host != other.host {
            return Self::default();
        }
        let focus = self.focus.filter(|focus| other.focus.as_ref() == Some(focus));
        let pointer = self.pointer.filter(|at| other.pointer.as_ref() == Some(at));
        let typed = focus.is_some() && self.typed && other.typed;
        Self { host: self.host, from: self.from, focus, typed, number: typed && self.number && other.number, pointer, held }
    }
}

/// What a branch that may not run leaves behind.
struct After {
    state: State,
    /// The turns before and in the branch whose focused field is not read, and those it typed over.
    pending: Vec<Turn>,
    turns: Vec<Turn>,
    wheels: Vec<Wheel>,
    refocused: bool,
}

struct Body<'h> {
    helpers: &'h HashMap<String, Rc<Helper>>,
    /// For a closure, the names of the code around it.
    outer: HashSet<String>,
    names: HashMap<String, Bound>,
    state: State,
    /// The fixture that the call around the current node drives.
    host: Option<String>,
    /// The fixture that the call around the current node takes or is a method of, when it is only one.
    reader: Option<Source>,
    /// The locals whose fixtures the code drove so far.
    driven: HashSet<String>,
    /// The locals that can hold a part of another fixture, or that can have given it one of theirs.
    mixed: HashSet<String>,
    /// The locals that the code gave another value so far.
    assigned: Vec<String>,
    moves_focus: bool,
    moves_pointer: bool,
    wheels: Vec<Wheel>,
    /// The fixture that `wheels` went to, when they were not only built.
    wheel_host: Option<String>,
    /// The turns whose focused field the test has not read or typed into since.
    pending: Vec<Turn>,
    /// Whether the body moved the focus to another control.
    refocused: bool,
    reads: HashSet<Read>,
    typed: HashSet<Control>,
    /// Whether the current node is in what an assertion checks, or in its message.
    asserts: bool,
    explains: bool,
    /// Whether the current node only tells where to click or point, or what to type.
    aims: bool,
    /// Whether the current node only finds the control that a local names: `let field = h.target(label);`.
    finds: bool,
    /// The parameters that the body names to click or point there or to type, and those that it uses in another way, with
    /// the parameter that holds the fixture it looks them up in.
    aimed: HashSet<usize>,
    used: HashSet<(usize, Option<usize>)>,
    /// For a closure, the same for the parameters of the code around it, by name.
    outer_aimed: HashSet<String>,
    outer_used: HashSet<String>,
    /// Whether the body changed the held modifiers.
    holds: bool,
    /// The closures in locals, and those that ran.
    closures: Vec<Rc<Helper>>,
    ran: Vec<Rc<Helper>>,
    /// The turns that the functions of the file it calls left pending, with their names.
    taken: Vec<(String, Turn)>,
    by_pointer: bool,
    /// The values of the code around a closure that the closure checks.
    checks: Vec<Saved>,
    turns: Vec<Turn>,
    fields: HashSet<String>,
}

/// Methods whose value is still the text that they are called on, or a part of it.
const SAME_TEXT: &[&str] = &[
    "as_ref",
    "as_str",
    "clone",
    "into",
    "replace",
    "to_lowercase",
    "to_owned",
    "to_string",
    "to_uppercase",
    "trim",
    "trim_end",
    "trim_end_matches",
    "trim_start",
    "trim_start_matches",
];

/// The locals that an expression gives to a function that does more than find a control: `label` in `vec2(scale(label), 0.0)`
/// and in `vec2(scale(label.trim()), 0.0)`.
struct Given<'b, 'h> {
    body: &'b Body<'h>,
    names: HashSet<String>,
}

impl Given<'_, '_> {
    /// Notes the local that an argument is, or whose text it has in another form. The size of a field, as in
    /// `bounds.width()`, is no text.
    fn give(&mut self, arg: &Expr) {
        match peel(arg) {
            Expr::Path(p) => self.names.extend(p.path.get_ident().map(ToString::to_string)),
            Expr::MethodCall(m) if SAME_TEXT.iter().any(|name| m.method == name) => self.give(&m.receiver),
            Expr::Index(i) if matches!(peel(&i.index), Expr::Range(_)) => self.give(&i.expr),
            Expr::Macro(m) if m.mac.path.is_ident("format") => evaluated_macro_args(&m.mac).iter().for_each(|arg| self.give(arg)),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for Given<'_, '_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        let args = match expr {
            Expr::Call(call) => Some(&call.args),
            Expr::MethodCall(call) => Some(&call.args),
            _ => None,
        };
        if let Some(args) = args
            && !self.body.locates(expr)
        {
            args.iter().for_each(|arg| self.give(arg));
        }
        visit::visit_expr(self, expr);
    }
}

impl<'h> Body<'h> {
    fn new(helpers: &'h HashMap<String, Rc<Helper>>, names: Vec<(String, Bound)>) -> Self {
        Self {
            helpers,
            outer: HashSet::new(),
            names: names.into_iter().collect(),
            state: State::default(),
            host: None,
            reader: None,
            driven: HashSet::new(),
            mixed: HashSet::new(),
            assigned: Vec::new(),
            moves_focus: false,
            moves_pointer: false,
            wheels: Vec::new(),
            wheel_host: None,
            pending: Vec::new(),
            refocused: false,
            reads: HashSet::new(),
            typed: HashSet::new(),
            asserts: false,
            explains: false,
            aims: false,
            finds: false,
            aimed: HashSet::new(),
            used: HashSet::new(),
            outer_aimed: HashSet::new(),
            outer_used: HashSet::new(),
            holds: false,
            closures: Vec::new(),
            ran: Vec::new(),
            taken: Vec::new(),
            by_pointer: false,
            checks: Vec::new(),
            turns: Vec::new(),
            fields: HashSet::new(),
        }
    }

    fn helper(self) -> Helper {
        let param = |turn: &Turn| self.source(turn.host.as_deref()?)?.index();
        let pending = self.pending.iter().map(|turn| Turn { host: None, from: param(turn), ..turn.clone() }).collect();
        let mut looked_up = HashMap::new();
        for (i, from) in &self.used {
            if let Some(from) = from
                && self.used.iter().all(|(used, other)| used != i || *other == Some(*from))
            {
                looked_up.insert(*i, *from);
            }
        }
        let State { host, from, focus, typed, number, pointer, held } = self.state;
        // `fn notch() -> Event` only builds a wheel, for the fixture of its caller. A body with a fixture keeps such an event
        // in a local, and when it sends that is not known.
        let wheels = if self.wheel_host.is_some() || host.is_none() { self.wheels } else { Vec::new() };
        Helper {
            host,
            from,
            moves_focus: self.moves_focus,
            focus: focus.map(|focus| (focus, typed)),
            number,
            moves_pointer: self.moves_pointer,
            pointer,
            wheels,
            reads: self.reads,
            typed: self.typed,
            aimed: self.aimed.into_iter().filter(|i| !self.used.iter().any(|(used, _)| used == i)).collect(),
            looked_up,
            places: false,
            found: None,
            shows: false,
            held: self.holds.then_some(held),
            pending,
            by_pointer: self.by_pointer,
            checks: self.checks,
        }
    }

    /// Whether the code built the fixture `host` itself.
    fn built(&self, host: &str) -> bool {
        matches!(self.names.get(local_of(host)), Some(Bound::Built { .. }))
    }

    /// The fixture `host` as the code knows it now, or the one in which it found the control that `host` names: `right`
    /// for `field` after `let field = right.target("Width");`.
    fn source(&self, host: &str) -> Option<Source> {
        let local = local_of(host);
        let (built, apart, param) = match self.names.get(local) {
            Some(Bound::Control(_, source)) => return source.clone(),
            Some(Bound::Built { apart }) => (true, *apart && !self.mixed.contains(local), None),
            Some(Bound::Taken(taken)) => (false, false, Some(taken.clone())),
            _ => (false, false, None),
        };
        Some(Source { host: host.to_owned(), built, apart, param })
    }

    /// The fixture that the caller of a helper gives it as the parameter `from`.
    fn given(&self, from: Option<usize>, args: &Punctuated<Expr, Token![,]>) -> Option<Source> {
        args.get(from?).and_then(host_of).and_then(|host| self.source(&host))
    }

    /// Whether the current call is about another fixture than the one of `turn`.
    fn is_elsewhere(&self, turn: &Turn) -> bool {
        self.reads_elsewhere(turn, self.reader.as_ref())
    }

    /// Whether a read of the fixture `reader` is one of another fixture than the one of `turn`. Neither may be another name
    /// of the other one, or a copy of its fields. That holds when the code built both and drove both, when it built the one
    /// that it reads apart from every other fixture, and for two parameters that cannot borrow the same fixture.
    fn reads_elsewhere(&self, turn: &Turn, reader: Option<&Source>) -> bool {
        let (Some(turned), Some(reader)) = (&turn.host, reader) else { return false };
        if local_of(turned) == local_of(&reader.host) {
            return false;
        }
        let driven = |host: &str| self.driven.contains(local_of(host));
        let param = self.source(turned).and_then(|source| source.param);
        let own = self.built(turned) && driven(turned);
        (own && reader.built && driven(&reader.host))
            || ((own || param.is_some()) && reader.apart)
            || param.zip(reader.param.as_ref()).is_some_and(|(turned, reader)| turned.excludes(reader))
    }

    /// The locals other than `except` that code names and that can hold a fixture or a part of one.
    fn holders(&self, code: impl quote::ToTokens, except: &str) -> Vec<String> {
        let words = Words::of(code.to_token_stream());
        let holds = |bound: &Bound| !matches!(bound, Bound::Control(Control::Label(_), None));
        let locals = self.names.iter().filter(|(name, bound)| *name != except && words.has(name) && holds(bound));
        locals.map(|(name, _)| name.clone()).chain(words.has("self").then(|| "self".to_owned())).collect()
    }

    /// Notes that code can put a part of a fixture that it names into the local `into`, or one of `into` into that fixture.
    fn mix(&mut self, into: &str, code: impl quote::ToTokens) {
        let holders = self.holders(code, into);
        if !holders.is_empty() {
            self.mixed.insert(into.to_owned());
            self.mixed.extend(holders);
        }
    }

    /// The same for the arguments of a call of a function: `attach(&mut left, &app)` can keep a handle of `app` in `left`.
    fn mix_arguments(&mut self, args: &Punctuated<Expr, Token![,]>) {
        let lent: Vec<String> = args.iter().filter(|arg| self.lends(arg)).filter_map(host_of).collect();
        for host in lent {
            self.mix(local_of(&host), args);
        }
    }

    /// Whether the event at the current node is only built, after the test drove a fixture: `let notch = wheel_lines(1.0);`.
    fn only_built(&self) -> bool {
        self.host.is_none() && self.state.host.is_some()
    }

    /// Follows a move of the focus to another control, after which the test can still check the field that had it.
    fn move_on(&mut self) {
        self.refocused = true;
        self.pending.iter_mut().for_each(|turn| turn.moved = true);
    }

    /// Follows text typed into a control: the turns that stepped it before it got the focus again are findings, since the
    /// text takes the place of its value. Text typed while it kept the focus can go after the value.
    fn type_over(&mut self, control: &Control) {
        self.typed.insert(control.clone());
        let Control::Label(label) = control else { return };
        let pending = std::mem::take(&mut self.pending);
        let gone = |turn: &Turn| turn.moved && turn.focused == *label && !self.is_elsewhere(turn);
        let (gone, kept): (Vec<Turn>, Vec<Turn>) = pending.into_iter().partition(gone);
        self.turns.extend(gone);
        self.pending = kept;
    }

    /// Keeps the turns of the closures that the body never runs: no code after them can read the focused field.
    fn report_unrun(&mut self) {
        let unrun = self.closures.iter().filter(|closure| !self.ran.iter().any(|ran| Rc::ptr_eq(ran, closure)));
        self.turns.extend(unrun.flat_map(|closure| closure.pending.iter().cloned()));
    }

    /// Follows a read of a control of the fixture `source`, which tells the test which one of two fields stepped.
    fn read(&mut self, control: &Control, checked: bool, source: Option<&Source>) {
        if self.explains {
            return;
        }
        if let Control::Label(label) = control {
            let pending = std::mem::take(&mut self.pending);
            let unread = |turn: &Turn| turn.focused != *label || (turn.moved && !checked) || self.reads_elsewhere(turn, source);
            self.pending = pending.into_iter().filter(unread).collect();
        }
        if !self.refocused || (checked && !self.typed.contains(control)) {
            self.tell(control, checked, source, self.wheels.len());
        }
    }

    /// Tells the caller of the body about a read of the fixture `source`, which came after the first `wheels` wheels. A
    /// fixture that the body built, and that it drove itself or built apart from every other one, is not the one of the
    /// caller.
    fn tell(&mut self, control: &Control, checked: bool, source: Option<&Source>, wheels: usize) {
        let read = Read { control: control.clone(), checked, from: source.and_then(Source::index) };
        let known = |source: &Source| {
            let local = local_of(&source.host);
            source.built && (source.apart || self.driven.contains(local)) && !self.outer.contains(local)
        };
        let own = source.filter(|source| known(source)).map(|source| local_of(&source.host));
        if own.is_none() || own == self.wheel_host.as_deref().map(local_of) {
            self.wheels.iter_mut().take(wheels).for_each(|wheel| {
                wheel.reads.insert(read.clone());
            });
        }
        if own.is_none() {
            self.reads.insert(read);
        }
    }

    /// Follows a mention of a control outside `number(..)`. `source` is the fixture that the code found it in, when no call
    /// around it is about one.
    fn mention(&mut self, control: &Control, source: Option<Source>) {
        if !self.aims {
            let source = self.reader.clone().or(source);
            self.read(control, self.asserts, source.as_ref());
        }
    }

    /// Takes over the turns that a function or closure called with `args` leaves pending, on the fixture `host` when it does
    /// not tell which one of its arguments has them; `held` tells whether the fixture held one of [`VIEW_KEYS`] before the
    /// call.
    fn take_pending(&mut self, helper: &Helper, args: &Punctuated<Expr, Token![,]>, held: bool, host: Option<&String>) {
        if held && helper.held.is_none() {
            return;
        }
        for turn in &helper.pending {
            let host = self.given(turn.from, args).map(|source| source.host).or_else(|| host.cloned());
            let built = turn.built || host.as_deref().is_some_and(|host| self.built(host));
            let turn = Turn { host, built, from: None, ..turn.clone() };
            if !self.pending.iter().any(|known| known.same(&turn)) {
                self.pending.push(turn);
            }
        }
    }

    /// Follows a change of the modifiers that the fixture holds, which leaves the focus where it is.
    fn hold(&mut self, held: bool) {
        self.turn_to_host();
        self.holds = true;
        self.state.held = held;
    }

    /// Forgets the state of another fixture than the one that the current call drives.
    fn turn_to_host(&mut self) {
        self.driven.extend(self.host.as_deref().map(|host| local_of(host).to_owned()));
        if self.state.host != self.host {
            let from = self.host.as_deref().and_then(|host| self.source(host)?.index());
            self.state = State { host: self.host.clone(), from, ..State::default() };
        }
    }

    fn focus(&mut self, focus: Option<Control>) {
        // After Tab or Escape, a test can still read the field that had the focus.
        if focus.is_some() {
            self.move_on();
        }
        self.turn_to_host();
        self.moves_focus = true;
        self.state.focus = focus;
        self.state.typed = false;
        self.state.number = false;
    }

    /// Follows text typed into the focused control; `number` tells whether it is a number.
    fn typed(&mut self, number: bool) {
        self.turn_to_host();
        self.state.typed = self.state.focus.is_some();
        self.state.number |= number && self.state.typed;
        if let Some(focus) = self.state.focus.clone() {
            self.type_over(&focus);
        }
        if let (true, Some(Control::Label(label))) = (number, &self.state.focus) {
            self.fields.insert(label.clone());
        }
    }

    fn point(&mut self, pointer: Option<Control>) {
        if self.only_built() {
            return;
        }
        self.turn_to_host();
        self.moves_pointer = true;
        self.state.pointer = pointer;
    }

    fn lose_focus(&mut self) {
        self.focus(None);
        self.point(None);
    }

    fn turn_wheel(&mut self, span: Span) {
        if self.only_built() {
            return;
        }
        self.turn_to_host();
        if self.state.held {
            return;
        }
        // A caller turns every one of them on one fixture.
        let same_host = self.wheel_host.is_none() || self.wheel_host == self.host;
        if !self.moves_focus && same_host && (self.state.pointer.is_some() || !self.moves_pointer) {
            if self.wheel_host.is_none() {
                self.wheels.clear();
                self.wheel_host.clone_from(&self.host);
            }
            // The state here holds none of the modifiers.
            let wheel = Wheel { from: self.state.from, over: self.state.pointer.clone(), lets_go: self.holds, reads: HashSet::new() };
            // One more like the last is told by the same reads.
            if self.wheels.last() != Some(&wheel) {
                self.wheels.push(wheel);
            }
        }
        if let State { focus: Some(Control::Label(focused)), typed: true, pointer: Some(Control::Label(over)), .. } = &self.state
            && focused != over
            && self.pending.iter().all(|turn| turn.focused != *focused || turn.over != *over || turn.host != self.host)
        {
            let built = self.host.as_deref().is_some_and(|host| self.built(host));
            let turn = Turn { focused: focused.clone(), over: over.clone(), span, host: self.host.clone(), built, from: None, moved: false };
            self.pending.push(turn);
        }
    }

    /// The control that an expression finds or is made from: `h.target("Width").center()`.
    fn control(&self, expr: &Expr) -> Option<Control> {
        let lookup = |name: &syn::Ident, args: &Punctuated<Expr, Token![,]>| {
            let name = name.to_string();
            // A function of the file can find another control than the one whose label it takes.
            if self.places(&name)
                && let Some(found) = self.helpers.get(&name).and_then(|helper| helper.found.as_ref())
            {
                return self.resolve(found, args);
            }
            let finds = |word: &str| matches!(word, "label" | "target" | "field" | "find" | "named" | "input" | "number" | "rect");
            if !name.split('_').any(finds) && !self.places(&name) {
                return None;
            }
            let mut found = args.iter().filter_map(|arg| self.control(arg));
            found.next().filter(|_| found.next().is_none())
        };
        match peel(expr) {
            Expr::Lit(syn::ExprLit { lit: Lit::Str(label), .. }) => Some(Control::Label(label.value())),
            Expr::Path(p) => match self.names.get(&p.path.get_ident()?.to_string())? {
                Bound::Control(control, _) => Some(control.clone()),
                _ => None,
            },
            Expr::Field(f) => self.control(&f.base),
            Expr::Try(t) => self.control(&t.expr),
            // A point beside the center: `field.center() + vec2(2.0, 0.0)`.
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_) | BinOp::Sub(_)) => self.control(&b.left),
            Expr::MethodCall(m) if m.args.is_empty() || matches!(m.method.to_string().as_str(), "expect" | "unwrap_or_else") => {
                // `h.width_spot()` finds a control when `h` is none.
                self.control(&m.receiver).or_else(|| lookup(&m.method, &m.args))
            }
            // In `h.target("Width").value.find("1")` the text is no label.
            Expr::MethodCall(m) if m.method == "find" && self.shows_value(&m.receiver) => self.control(&m.receiver),
            Expr::MethodCall(m) => lookup(&m.method, &m.args),
            Expr::Call(c) => match &*c.func {
                Expr::Path(p) => lookup(&p.path.segments.last()?.ident, &c.args),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether an expression has a value that a control showed, also one that a local saved or a function of the file gives:
    /// `h.number("Width").to_string()`.
    fn shows_value(&self, expr: &Expr) -> bool {
        let reads = |name: &syn::Ident| {
            let name = name.to_string();
            !self.names.contains_key(&name) && self.helpers.get(&name).is_some_and(|helper| helper.shows)
        };
        saves_value(expr)
            || match peel(expr) {
                Expr::Path(p) => {
                    let bound = p.path.get_ident().and_then(|name| self.names.get(&name.to_string()));
                    matches!(bound, Some(Bound::Saved(_)))
                }
                Expr::Field(f) => self.shows_value(&f.base),
                Expr::Try(t) => self.shows_value(&t.expr),
                Expr::MethodCall(m) => reads(&m.method) || self.shows_value(&m.receiver),
                Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|name| reads(&name.ident))),
                _ => false,
            }
    }

    /// Whether an expression only names a control or tells where it is, and reads no value of it:
    /// `h.target("Width").center()`, and not `h.target("Width").value`. A function of the file can read the control that it
    /// finds, unless it does nothing else than find it.
    fn locates(&self, expr: &Expr) -> bool {
        let finds = |name: &syn::Ident, args: &Punctuated<Expr, Token![,]>| {
            let name = name.to_string();
            let word = |word: &str| matches!(word, "by" | "label" | "target" | "field" | "find" | "named" | "rect");
            let known = self.helpers.contains_key(&name) || self.names.contains_key(&name);
            let finds = self.places(&name) || (!known && name.split('_').all(word));
            // `h.width_spot()` finds a control without a label.
            let named = !args.is_empty() || (self.places(&name) && self.helpers.get(&name).is_some_and(|helper| helper.found.is_some()));
            named && finds && args.iter().all(|arg| self.locates(arg))
        };
        match peel(expr) {
            Expr::Lit(syn::ExprLit { lit: Lit::Str(_), .. }) => true,
            Expr::Path(p) => {
                let bound = p.path.get_ident().and_then(|name| self.names.get(&name.to_string()));
                !matches!(bound, Some(Bound::Saved(_)))
            }
            Expr::Field(f) => matches!(&f.member, Member::Named(name) if name == "rect") && self.locates(&f.base),
            Expr::Try(t) => self.locates(&t.expr),
            // An offset can hold the value of a control: `field.center() + vec2(field.value.len() as f32, 0.0)`.
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_) | BinOp::Sub(_)) => {
                let offset = Words::of(b.right.to_token_stream());
                let shows = |bound: &Bound| matches!(bound, Bound::Control(..) | Bound::Outer(_) | Bound::Saved(_) | Bound::Closure(..));
                let named = |(name, bound): (&String, &Bound)| shows(bound) && offset.has(name);
                // A function of the file can read a control for the offset.
                let runs = |(name, helper): (&String, &Rc<Helper>)| !helper.places && offset.has(name);
                let reads = self.names.iter().any(named) || self.helpers.iter().any(runs);
                self.locates(&b.left) && offset.strings.is_empty() && !reads
            }
            Expr::MethodCall(m) => {
                let place = matches!(m.method.to_string().as_str(), "center" | "rect" | "unwrap" | "expect");
                // `find` on a text looks for a part of it.
                let in_text = m.method == "find" && self.shows_value(&m.receiver);
                (!in_text && finds(&m.method, &m.args)) || (place && self.locates(&m.receiver) && m.args.iter().all(|arg| self.locates(arg)))
            }
            Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|name| finds(&name.ident, &c.args))),
            _ => false,
        }
    }

    /// Whether the body of a function only finds a control or a place, with or without locals on the way, the control that it
    /// finds then, and whether its value is one that a control showed.
    fn answer(&mut self, block: &Block) -> (bool, Option<Control>, bool) {
        let Some((Stmt::Expr(found, None), locals)) = block.stmts.split_last() else { return (false, None, false) };
        let mut only = true;
        let mut control = None;
        let mut shows = false;
        // `let h = h;` forgets the state of the fixture, which the function leaves to its caller.
        let state = self.state.clone();
        self.scope(|body| {
            for local in locals {
                match local {
                    Stmt::Local(syn::Local { pat, init: Some(init), .. }) => {
                        only &= init.diverge.is_none() && body.locates(&init.expr);
                        let bound = body.bound(&init.expr);
                        body.bind(pat, bound);
                    }
                    _ => only = false,
                }
            }
            only &= body.locates(found);
            control = body.control(found).filter(|_| only);
            shows = body.shows_value(found);
        });
        self.state = state;
        (only, control, shows)
    }

    /// Whether `name` is a function of the file that only finds a control or a place.
    fn places(&self, name: &str) -> bool {
        !self.names.contains_key(name) && self.helpers.get(name).is_some_and(|helper| helper.places)
    }

    /// Notes that the body uses each parameter whose name `holds`, and looks it up in the fixture of the parameter `from`.
    fn use_named(&mut self, holds: impl Fn(&str) -> bool, from: Option<usize>) {
        for (_, bound) in self.names.iter().filter(|(name, _)| holds(name)) {
            match bound {
                Bound::Control(Control::Param(i), _) => {
                    self.used.insert((*i, from));
                }
                Bound::Outer(outer) => {
                    self.outer_used.insert(outer.clone());
                }
                _ => {}
            }
        }
    }

    /// The closure or the function of the file that a call runs.
    fn known(&mut self, name: &str, method: bool) -> Option<Rc<Helper>> {
        if let (false, Some(Bound::Closure(helper, checks))) = (method, self.names.get(name)) {
            let (helper, checks) = (Rc::clone(helper), checks.clone());
            self.ran.push(Rc::clone(&helper));
            self.check_all(&checks);
            return Some(helper);
        }
        let helper = self.helpers.get(name).cloned()?;
        self.by_pointer |= helper.by_pointer;
        self.taken.extend(helper.pending.iter().map(|turn| (name.to_owned(), turn.clone())));
        Some(helper)
    }

    /// The control of the caller that a helper names, which a call with `args` runs.
    fn resolve(&self, control: &Control, args: &Punctuated<Expr, Token![,]>) -> Option<Control> {
        match control {
            Control::Label(_) => Some(control.clone()),
            Control::Param(i) => args.get(*i).and_then(|arg| self.control(arg)),
        }
    }

    fn read_all(&mut self, reads: &HashSet<Read>, args: &Punctuated<Expr, Token![,]>) {
        for Read { control, checked, from } in reads {
            if let Some(control) = self.resolve(control, args) {
                let source = if from.is_some() { self.given(*from, args) } else { self.reader.clone() };
                self.read(&control, *checked, source.as_ref());
            }
        }
    }

    /// Reads an argument that a function only clicks or points at. The name of a field there reads nothing, and an offset
    /// from the field can read a value.
    fn visit_aimed(&mut self, arg: &Expr) {
        match peel(arg) {
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_) | BinOp::Sub(_)) && !self.locates(arg) => {
                self.visit_aimed(&b.left);
                self.visit_expr(&b.right);
            }
            _ => {
                let aims = self.aims || self.locates(arg);
                let outer = std::mem::replace(&mut self.aims, aims);
                self.visit_expr(arg);
                self.aims = outer;
            }
        }
    }

    /// Follows the call of a function of the file or of a closure in a local.
    fn run(&mut self, helper: &Helper, args: &Punctuated<Expr, Token![,]>, span: Span) {
        let number = numbers(args);
        let held = self.state.held && self.state.host == self.host;
        // A place to click that a function finds is not read, and what another function gives there can hold a value.
        let aims = self.aims && helper.places;
        if !aims {
            self.read_all(&helper.reads, args);
        }
        if helper.moves_focus && !args.is_empty() {
            // The name of the field to focus next does not read the field.
            self.move_on();
        }
        for (i, arg) in args.iter().enumerate() {
            if helper.aimed.contains(&i) {
                self.visit_aimed(arg);
            } else {
                // The name of a control goes to the fixture that the function looks it up in.
                let reader = self.given(helper.looked_up.get(&i).copied(), args).or_else(|| self.reader.clone());
                let outer = (std::mem::replace(&mut self.reader, reader), std::mem::replace(&mut self.aims, aims));
                self.visit_expr(arg);
                (self.reader, self.aims) = outer;
            }
        }
        for wheel in &helper.wheels {
            let host = self.given(wheel.from, args).map(|source| source.host);
            self.driving(host, self.reader.clone(), |body| {
                if let Some(over) = &wheel.over {
                    body.point(body.resolve(over, args));
                }
                if wheel.lets_go {
                    body.hold(false);
                }
                if !holds_view_key(args) {
                    body.turn_wheel(span);
                    body.read_all(&wheel.reads, args);
                }
            });
        }
        if helper.moves_focus && !helper.typed.is_empty() {
            self.move_on();
        }
        for control in &helper.typed {
            if let Some(control) = self.resolve(control, args) {
                self.type_over(&control);
            }
        }
        let host = self.given(helper.from, args).map(|source| source.host);
        self.driving(host, self.reader.clone(), |body| body.leave(helper, args, number));
        // A call that takes two fixtures can turn the wheel on either one, unless the function tells which.
        let only = |host: &String| self.host.as_ref() == Some(host) && args.iter().all(|arg| !self.lends(arg) || host_of(arg).as_ref() == Some(host));
        let host = self.reader.as_ref().map(|reader| reader.host.clone()).filter(only);
        self.take_pending(helper, args, held, host.as_ref());
    }

    /// Follows what a call of `helper` leaves focused, pointed at and held.
    fn leave(&mut self, helper: &Helper, args: &Punctuated<Expr, Token![,]>, number: bool) {
        if helper.moves_focus {
            let (focus, typed) = helper.focus.as_ref().and_then(|(focus, typed)| Some((self.resolve(focus, args)?, *typed))).unzip();
            self.focus(focus);
            if typed == Some(true) {
                self.typed(number || helper.number);
            }
        }
        if helper.moves_pointer {
            self.point(helper.pointer.as_ref().and_then(|pointer| self.resolve(pointer, args)));
        }
        if let Some(held) = helper.held {
            self.hold(held);
        }
    }

    /// Follows a closure that a call takes. It runs in the call, or not at all.
    fn lend_closure(&mut self, helper: &Helper) {
        let held = self.state.held && self.state.host == helper.host;
        self.read_all(&helper.reads, &Punctuated::new());
        if helper.moves_focus {
            self.lose_focus();
        }
        if let Some(held) = helper.held {
            self.hold(held);
        }
        self.take_pending(helper, &Punctuated::new(), held, None);
    }

    /// Follows the call of a function (`method` false) or a method.
    fn call(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>, method: bool, span: Span) {
        if name == "number"
            && let Some((control, arg)) = args.iter().find_map(|arg| Some((self.control(arg)?, arg)))
        {
            if let Control::Label(label) = &control {
                self.fields.insert(label.clone());
            }
            let source = self.reader.clone().or_else(|| self.source_of(arg));
            self.read(&control, true, source.as_ref());
        }
        if let Some(helper) = self.known(name, method) {
            self.run(&helper, args, span);
            return;
        }
        let words = Words::of(args.to_token_stream());
        // Methods of a harness in another file go by a word of their name, such as `rig.open_dialog()`.
        let acts = |word: &str| {
            matches!(
                word,
                "click"
                    | "press"
                    | "release"
                    | "drag"
                    | "scrub"
                    | "tap"
                    | "touch"
                    | "hold"
                    | "access"
                    | "focus"
                    | "type"
                    | "enter"
                    | "pick"
                    | "choose"
                    | "select"
                    | "open"
                    | "close"
            )
        };
        let clicks = matches!(name, "click" | "click_at" | "double_click" | "double_click_at" | "triple_click" | "triple_click_at");
        let types = matches!(name, "type_text" | "type_key" | "Text" | "Paste");
        let points = matches!(name, "moved" | "pointer_moved" | "PointerMoved" | "hover" | "hover_at");
        if clicks && !args.is_empty() {
            self.move_on();
        }
        let outer = self.aims;
        self.aims |= clicks || types || points;
        for arg in args {
            self.visit_expr(arg);
            // An offset from the place can hold a value that another function reads: `field.center() + vec2(scale(label), 0.0)`.
            if (clicks || points)
                && let Expr::Binary(b) = peel(arg)
            {
                let mut given = Given { body: &*self, names: HashSet::new() };
                given.visit_expr(&b.right);
                let names = given.names;
                self.use_named(|name| names.contains(name), None);
            }
        }
        self.aims = outer;
        let first = || args.iter().find_map(|arg| self.control(arg));
        if clicks {
            let control = first();
            self.focus(control.clone());
            self.point(control);
        } else if types {
            if leaves(&words) {
                self.lose_focus();
            } else {
                self.typed(numbers(args));
            }
        } else if points {
            let control = first();
            self.point(control);
        } else if matches!(name, "wheel" | "wheel_lines" | "trackpad") {
            if !holds_view_key(args) {
                self.turn_wheel(span);
            }
        } else if name == "gone" {
            self.point(None);
        } else if name == "hold"
            && method
            && let Some(held) = held_modifiers(args)
        {
            self.hold(held);
        } else if name.split('_').any(|word| matches!(word, "key" | "keys" | "chord")) {
            // A key from a variable can be Tab.
            if !words.has("Key") || leaves(&words) {
                self.lose_focus();
            }
        } else if matches!(name, "press" | "release" | "secondary" | "middle" | "window_blurred" | "focus")
            || (method && name.split('_').any(acts))
            || (!method && args.iter().any(|arg| self.lends(arg)))
        {
            self.lose_focus();
        }
    }

    /// Whether an argument lets a function of another file change what it borrows, such as the fixture.
    fn lends(&self, arg: &Expr) -> bool {
        match arg {
            Expr::Reference(r) => r.mutability.is_some(),
            Expr::Path(p) => p.path.get_ident().is_some_and(|name| match self.names.get(&name.to_string()) {
                Some(Bound::Taken(taken)) => taken.mutable,
                Some(Bound::Mutable) => true,
                _ => false,
            }),
            _ => false,
        }
    }

    /// The fixture that the arguments of a call borrow, when it is only one: `left` in `check(&left, "Width")`, and in
    /// `check(left, "Width")` when `left` is a reference that the function takes.
    fn borrowed(&self, args: &Punctuated<Expr, Token![,]>) -> Option<Source> {
        let taken = |name: &syn::Ident| matches!(self.names.get(&name.to_string()), Some(Bound::Taken(_)));
        let mut borrowed = args.iter().filter(|arg| match arg {
            Expr::Reference(_) => true,
            Expr::Path(p) => p.path.get_ident().is_some_and(taken),
            _ => false,
        });
        let only = borrowed.next().filter(|_| borrowed.next().is_none())?;
        self.source(&host_of(only)?)
    }

    /// The fixture that a value or a control comes from: `h` in `h.target("Width").value` and in `number(&h, "Width").abs()`.
    fn source_of(&self, expr: &Expr) -> Option<Source> {
        if let Some(host) = host_of(expr) {
            return self.source(&host);
        }
        match peel(expr) {
            Expr::Call(c) => self.borrowed(&c.args),
            Expr::MethodCall(m) => self.source_of(&m.receiver),
            Expr::Field(f) => self.source_of(&f.base),
            Expr::Try(t) => self.source_of(&t.expr),
            _ => None,
        }
    }

    fn bind(&mut self, pat: &Pat, bound: Bound) {
        struct Names<'n>(&'n mut HashMap<String, Bound>);
        impl<'ast> Visit<'ast> for Names<'_> {
            fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
                self.0.insert(p.ident.to_string(), Bound::Other);
                visit::visit_pat_ident(self, p);
            }
        }
        Names(&mut self.names).visit_pat(pat);
        if let Some(name) = bound_name(pat) {
            self.names.insert(name, bound);
        }
        // `let mut h = harness();` again is another fixture.
        let mut bound = HashMap::new();
        Names(&mut bound).visit_pat(pat);
        if self.state.host.as_ref().is_some_and(|host| bound.contains_key(local_of(host))) {
            self.state = State::default();
        }
    }

    /// Reads a closure on its own, since it can run at any time.
    fn closure(&mut self, e: &ExprClosure) -> Helper {
        let mut body = Body::new(self.helpers, Vec::new());
        body.outer.extend(self.names.keys().cloned());
        body.names.clone_from(&self.names);
        body.driven.clone_from(&self.driven);
        body.mixed.clone_from(&self.mixed);
        body.names.iter_mut().for_each(|(name, bound)| match bound {
            // An outer parameter has no place in the closure's arguments.
            Bound::Control(Control::Param(_), _) | Bound::Outer(_) => *bound = Bound::Outer(name.clone()),
            Bound::Control(_, Some(source)) => source.param = None,
            Bound::Taken(taken) => *bound = if taken.mutable { Bound::Mutable } else { Bound::Other },
            // A value saved before the closure tells nothing of a wheel in the closure or between the two.
            Bound::Saved(saved) => *saved = Saved { around: vec![std::mem::take(saved)], ..Saved::default() },
            Bound::Closure(_, checks) if !checks.is_empty() => {
                *checks = vec![Saved { around: std::mem::take(checks), ..Saved::default() }];
            }
            _ => {}
        });
        for (i, pat) in e.inputs.iter().enumerate() {
            let (pat, ty) = match pat {
                Pat::Type(typed) => (&*typed.pat, Some(&*typed.ty)),
                pat => (pat, None),
            };
            let (_, bound) = param(i, pat, ty);
            body.bind(pat, bound);
        }
        body.visit_expr(&e.body);
        self.use_named(|name| body.outer_used.contains(name), None);
        for name in &body.outer_aimed {
            match self.names.get(name) {
                Some(Bound::Control(Control::Param(i), _)) => {
                    self.aimed.insert(*i);
                }
                Some(Bound::Outer(outer)) => {
                    self.outer_aimed.insert(outer.clone());
                }
                _ => {}
            }
        }
        self.ran.append(&mut body.ran);
        self.closures.append(&mut body.closures);
        self.turns.append(&mut body.turns);
        self.fields.extend(std::mem::take(&mut body.fields));
        self.taken.append(&mut body.taken);
        self.by_pointer |= body.by_pointer;
        self.mixed.extend(std::mem::take(&mut body.mixed));
        let from = self.assigned.len();
        self.assigned.append(&mut body.assigned);
        self.forget_assigned(from);
        body.helper()
    }

    /// Forgets what the locals assigned since `from` were bound to: that code may not have run.
    fn forget_assigned(&mut self, from: usize) {
        for name in self.assigned.iter().skip(from) {
            if let Some(bound) = self.names.get_mut(name) {
                *bound = Bound::Other;
            }
        }
    }

    /// Runs `read` in a scope of its own.
    fn scope(&mut self, read: impl FnOnce(&mut Self)) {
        let (names, from) = (self.names.clone(), self.assigned.len());
        read(self);
        self.names = names;
        self.forget_assigned(from);
    }

    /// What an expression saves of the controls that it reads now, or copies from a local that saved it before:
    /// `h.target("Width").value`, `stepped.clone()`, `stepped - before`.
    fn saved(&self, expr: &Expr) -> Option<Saved> {
        match peel(expr) {
            Expr::Path(p) => match self.names.get(&p.path.get_ident()?.to_string())? {
                Bound::Saved(saved) => Some(saved.clone()),
                _ => None,
            },
            // The right side may not run.
            Expr::Binary(b) if matches!(b.op, BinOp::And(_) | BinOp::Or(_)) => self.saved(&b.left),
            Expr::Binary(b) => match (self.saved(&b.left), self.saved(&b.right)) {
                (Some(mut left), Some(right)) => {
                    for turn in right.turns {
                        if !left.turns.iter().any(|known| known.same(&turn)) {
                            left.turns.push(turn);
                        }
                    }
                    for read in right.reads {
                        if !left.reads.contains(&read) {
                            left.reads.push(read);
                        }
                    }
                    for saved in right.around {
                        if !left.around.contains(&saved) {
                            left.around.push(saved);
                        }
                    }
                    Some(left)
                }
                (left, right) => left.or(right),
            },
            expr if saves_value(expr) => {
                let control = self.control(expr)?;
                let source = self.source_of(expr);
                let shown = |turn: &&Turn| {
                    matches!(&control, Control::Label(label) if turn.focused == *label) && !self.reads_elsewhere(turn, source.as_ref())
                };
                let turns = self.pending.iter().filter(shown).cloned().collect();
                // Text typed into the control after a move of the focus took the place of its value.
                let typed_over = self.refocused && self.typed.contains(&control);
                let read = SavedRead { control, source, wheels: self.wheels.len(), hosted: self.wheel_host.is_some() };
                Some(Saved { turns, reads: if typed_over { Vec::new() } else { vec![read] }, around: Vec::new() })
            }
            Expr::Field(f) => self.saved(&f.base),
            Expr::Try(t) => self.saved(&t.expr),
            Expr::Cast(c) => self.saved(&c.expr),
            Expr::MethodCall(m) if m.args.is_empty() || matches!(m.method.to_string().as_str(), "expect" | "find" | "unwrap_or_else") => {
                self.saved(&m.receiver)
            }
            _ => None,
        }
    }

    /// Follows an assertion on a saved value, which checks the turns before the value was saved.
    fn check_saved(&mut self, saved: &Saved) {
        self.pending.retain(|turn| !saved.turns.iter().any(|shown| shown.same(turn)));
        for SavedRead { control, source, wheels, hosted } in &saved.reads {
            // The wheels that were only built are gone once the body turns one on a fixture.
            let before = if *hosted == self.wheel_host.is_some() { *wheels } else { 0 };
            self.tell(control, true, source.as_ref(), before);
        }
        for around in &saved.around {
            if !self.checks.contains(around) {
                self.checks.push(around.clone());
            }
        }
    }

    /// Follows the call of a closure that checks the values `checks`.
    fn check_all(&mut self, checks: &[Saved]) {
        if !self.explains {
            checks.iter().for_each(|saved| self.check_saved(saved));
        }
    }

    /// What a local with the value `init` is bound to.
    fn bound(&self, init: &Expr) -> Bound {
        if self.lends(init) {
            return Bound::Mutable;
        }
        let value = saves_value(init);
        if !value && let Some(control) = self.control(init) {
            return Bound::Control(control, self.source_of(init));
        }
        if let Some(saved) = self.saved(init) {
            return Bound::Saved(saved);
        }
        if value {
            return Bound::Other;
        }
        // `h.left()` and `(&mut left, &mut right)` hold a fixture that has a name already.
        let words = Words::of(init.to_token_stream());
        let borrows = host_of(init).is_some() || words.has("mut") || self.driven.iter().any(|local| words.has(local));
        if borrows { Bound::Other } else { Bound::Built { apart: self.holders(init, "").is_empty() } }
    }

    /// Notes the locals whose fixtures can have a part in the value `init` of another local, such as `app` in
    /// `let handle = app.clone();`. A control and a saved value only show what the fixture held.
    fn mix_value(&mut self, init: &Expr, bound: &Bound) {
        if !matches!(bound, Bound::Control(..) | Bound::Saved(_) | Bound::Built { apart: true }) {
            self.mixed.extend(self.holders(init, ""));
        }
    }

    /// Runs `read` on a call that drives the fixture `host`, or on one inside the call around it, and that is about the
    /// fixture `reader`.
    fn driving(&mut self, host: Option<String>, reader: Option<Source>, read: impl FnOnce(&mut Self)) {
        let outer = (self.host.clone(), std::mem::replace(&mut self.reader, reader));
        if host.is_some() {
            self.host = host;
        }
        read(self);
        (self.host, self.reader) = outer;
    }

    /// Runs `read` on a branch that may not run.
    fn branch(&mut self, read: impl FnOnce(&mut Self)) -> After {
        let (state, pending, wheels, refocused) = (self.state.clone(), self.pending.clone(), self.wheels.clone(), self.refocused);
        let turns = std::mem::take(&mut self.turns);
        self.scope(read);
        After {
            state: std::mem::replace(&mut self.state, state),
            pending: std::mem::replace(&mut self.pending, pending),
            turns: std::mem::replace(&mut self.turns, turns),
            wheels: std::mem::replace(&mut self.wheels, wheels),
            refocused: std::mem::replace(&mut self.refocused, refocused),
        }
    }

    /// Goes on after one of `branches`. A read on one of them counts for the turns before them, and not for those on
    /// another one.
    fn join(&mut self, branches: Vec<After>) {
        let Some(state) = branches.iter().map(|after| after.state.clone()).reduce(State::merge) else { return };
        self.state = state;
        self.refocused = branches.iter().all(|after| after.refocused);
        let mut read = std::mem::take(&mut self.pending);
        read.retain(|turn| !branches.iter().all(|after| after.pending.iter().chain(&after.turns).any(|left| left.same(turn))));
        let unread = |turn: &Turn| !read.iter().any(|read| read.same(turn));
        let before = self.wheels.len();
        for After { pending, turns, wheels, .. } in branches {
            for (i, wheel) in wheels.into_iter().enumerate() {
                match self.wheels.get_mut(i).filter(|_| i < before) {
                    Some(known) => known.reads.extend(wheel.reads),
                    None => self.wheels.push(wheel),
                }
            }
            self.turns.extend(turns.into_iter().filter(unread));
            for turn in pending.into_iter().filter(unread) {
                match self.pending.iter_mut().find(|known| known.same(&turn)) {
                    Some(known) => known.moved &= turn.moved,
                    None => self.pending.push(turn),
                }
            }
        }
    }
}

/// The local or field that holds the fixture an expression drives: `h` in `h.fixture.frame(events)`, `rig.left` in
/// `rig.left.type_into("Width", "1")`.
fn host_of(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::MethodCall(m) => host_of(&m.receiver),
        // A harness and the fixture in it have the same focus.
        Expr::Field(f) if matches!(&f.member, Member::Named(name) if name == "fixture") => host_of(&f.base),
        Expr::Field(f) => Some(format!("{}.{}", host_of(&f.base)?, f.member.to_token_stream())),
        Expr::Index(i) => Some(format!("{}[{}]", host_of(&i.expr)?, i.index.to_token_stream())),
        Expr::Path(p) => Some(p.path.get_ident()?.to_string()),
        _ => None,
    }
}

/// Whether a field or a method tells what a control shows. In a click argument it is a read, and not a place.
fn tells_value(name: &syn::Ident) -> bool {
    matches!(name.to_string().as_str(), "number" | "text" | "text_of" | "value" | "value_of")
}

/// Whether an expression is what a control shows now, or is made of it: `h.number("Width") - 1.0`, `field.value.clone()`.
fn saves_value(expr: &Expr) -> bool {
    // `field_number("Width")`, and not `find_number("Width")`, which gives the control.
    let reads = |name: &syn::Ident| {
        let name_text = name.to_string();
        let finds = name_text.split('_').any(|word| matches!(word, "by" | "find" | "label" | "named" | "rect" | "target"));
        tells_value(name) || (!finds && ["_number", "_text", "_value"].iter().any(|end| name_text.ends_with(end)))
    };
    match peel(expr) {
        Expr::Field(f) => matches!(&f.member, Member::Named(name) if tells_value(name)) || saves_value(&f.base),
        Expr::Try(t) => saves_value(&t.expr),
        Expr::Binary(b) => saves_value(&b.left) || saves_value(&b.right),
        Expr::MethodCall(m) => reads(&m.method) || saves_value(&m.receiver),
        Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|name| reads(&name.ident))),
        _ => false,
    }
}

/// The local that a host from [`host_of`] starts with.
fn local_of(host: &str) -> &str {
    host.split(['.', '[']).next().unwrap_or(host)
}

/// Whether text is a number, with or without a unit: `-12.5`, `30%`, `4 mm`.
fn is_number(text: &str) -> bool {
    text.trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace() || matches!(c, '%' | '\u{b0}')).trim_start().parse::<f64>().is_ok()
}

/// Whether a key takes the focus away from a field.
fn leaves(words: &Words) -> bool {
    words.has("Tab") || words.has("Escape")
}

/// Whether the arguments of a call that types hold a number.
fn numbers(args: &Punctuated<Expr, Token![,]>) -> bool {
    Words::of(args.to_token_stream()).strings.iter().any(|text| is_number(text))
}

/// Alt, Control and Command, with which a wheel goes to the view under the pointer.
const VIEW_KEYS: [&str; 8] = ["ALT", "CTRL", "COMMAND", "MAC_CMD", "alt", "ctrl", "command", "mac_cmd"];

/// Whether code names one of [`VIEW_KEYS`]. The field `alt: false` holds no key.
fn holds_view_key<'e>(code: impl IntoIterator<Item = &'e Expr>) -> bool {
    struct Keys(bool);
    impl<'ast> Visit<'ast> for Keys {
        fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
            let off = matches!(&field.expr, Expr::Lit(syn::ExprLit { lit: Lit::Bool(on), .. }) if !on.value);
            if !off {
                visit::visit_field_value(self, field);
            }
        }

        fn visit_ident(&mut self, name: &'ast syn::Ident) {
            self.0 |= VIEW_KEYS.iter().any(|key| name == key);
        }

        fn visit_macro(&mut self, mac: &'ast Macro) {
            let words = Words::of(mac.tokens.clone());
            self.0 |= VIEW_KEYS.iter().any(|key| words.has(key));
        }
    }
    let mut keys = Keys(false);
    code.into_iter().for_each(|expr| keys.visit_expr(expr));
    keys.0
}

/// Whether the modifiers that `Fixture::hold` takes can have one of [`VIEW_KEYS`]; `None` for another `hold(..)`, such as one
/// that takes a closure.
fn held_modifiers(args: &Punctuated<Expr, Token![,]>) -> Option<bool> {
    let held = args.first().filter(|held| args.len() == 1 && !matches!(held, Expr::Closure(_)))?;
    // A local can hold any of them.
    Some(holds_view_key(args) || !Words::of(held.to_token_stream()).has("Modifiers"))
}

impl<'ast> Visit<'ast> for Body<'_> {
    // The walk over the file visits nested items.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.scope(|body| visit::visit_block(body, block));
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let bound = match &local.init {
            Some(init) => {
                let bound = if let Expr::Closure(closure) = peel(&init.expr) {
                    let closure = Rc::new(self.closure(closure));
                    self.closures.push(Rc::clone(&closure));
                    let checks = closure.checks.clone();
                    Bound::Closure(closure, checks)
                } else {
                    // The body can still read the control through the local, which `let Ok(value) = ..` does not name.
                    let finds = bound_name(&local.pat).is_some() && self.control(&init.expr).is_some() && self.locates(&init.expr);
                    let outer = std::mem::replace(&mut self.finds, finds);
                    self.visit_expr(&init.expr);
                    self.finds = outer;
                    self.bound(&init.expr)
                };
                self.mix_value(&init.expr, &bound);
                if let Some((_, diverges)) = &init.diverge {
                    let state = self.state.clone();
                    let other = self.branch(|body| body.visit_expr(diverges));
                    let on = self.branch(|_| {});
                    self.join(vec![other, on]);
                    // The code after it runs on one of the two only.
                    self.state = state;
                }
                bound
            }
            None => Bound::Other,
        };
        self.bind(&local.pat, bound);
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.bind(&e.pat, Bound::Other);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        let mut branches = Vec::new();
        // `if let` binds names for the first branch only.
        self.scope(|body| {
            body.visit_expr(&e.cond);
            branches.push(body.branch(|body| body.visit_block(&e.then_branch)));
        });
        branches.push(self.branch(|body| {
            if let Some((_, other)) = &e.else_branch {
                body.visit_expr(other);
            }
        }));
        self.join(branches);
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        self.visit_expr(&e.expr);
        let arm = |arm: &'ast syn::Arm| {
            self.branch(|body| {
                body.bind(&arm.pat, Bound::Other);
                visit::visit_arm(body, arm);
            })
        };
        let arms = e.arms.iter().map(arm).collect();
        self.join(arms);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        let runs = self.branch(|body| {
            body.bind(&e.pat, Bound::Other);
            body.visit_block(&e.body);
        });
        let skips = self.branch(|_| {});
        self.join(vec![runs, skips]);
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        let runs = self.branch(|body| visit::visit_expr_while(body, e));
        let skips = self.branch(|_| {});
        self.join(vec![runs, skips]);
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        let closure = self.closure(e);
        self.check_all(&closure.checks);
        self.lend_closure(&closure);
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        match &*e.func {
            Expr::Path(p) => {
                if let Some(name) = p.path.segments.last() {
                    let name = name.ident.to_string();
                    // `type_into(&mut fixture, "Width", "1")`, or a closure that holds the fixture.
                    let lent = e.args.iter().find(|arg| self.lends(arg)).and_then(host_of);
                    let host = lent.or_else(|| match self.names.get(&name) {
                        Some(Bound::Closure(helper, _)) => helper.host.clone(),
                        _ => None,
                    });
                    self.mix_arguments(&e.args);
                    self.driving(host, self.borrowed(&e.args), |body| body.call(&name, &e.args, false, e.span()));
                }
            }
            _ => visit::visit_expr_call(self, e),
        }
    }

    fn visit_expr_field(&mut self, e: &'ast syn::ExprField) {
        if !matches!(&e.member, Member::Named(name) if tells_value(name)) {
            visit::visit_expr_field(self, e);
            return;
        }
        let outer = std::mem::replace(&mut self.aims, false);
        // `left.check(field.value)` reads the fixture that `field` is in, and not `left`.
        let source = self.source_of(&e.base).or_else(|| self.reader.clone());
        let reader = std::mem::replace(&mut self.reader, source);
        visit::visit_expr_field(self, e);
        self.reader = reader;
        self.aims = outer;
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if self.aims && tells_value(&e.method) {
            self.aims = false;
            self.visit_expr_method_call(e);
            self.aims = true;
            return;
        }
        self.visit_expr(&e.receiver);
        let off = matches!(e.args.first(), Some(Expr::Lit(syn::ExprLit { lit: Lit::Bool(on), .. })) if !on.value);
        self.by_pointer |= e.method == "pointer_scoped_field_wheel" && !off;
        let host = host_of(&e.receiver);
        if let Some(host) = &host {
            self.mix(local_of(host), &e.args);
        }
        let reader = host.as_deref().and_then(|host| self.source(host));
        self.driving(host, reader, |body| body.call(&e.method.to_string(), &e.args, true, e.method.span()));
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        let Expr::Path(p) = &*e.left else {
            // `log.last = left.fixture.tree();`
            if let Some(host) = host_of(&e.left) {
                self.mix(local_of(&host), &e.right);
            }
            return;
        };
        let Some(name) = p.path.get_ident().map(ToString::to_string) else { return };
        // `h = harness();` is another fixture.
        if self.state.host.as_deref().map(local_of) == Some(name.as_str()) {
            self.state = State::default();
        }
        let bound = self.bound(&e.right);
        self.mix_value(&e.right, &bound);
        self.names.insert(name.clone(), bound);
        self.assigned.push(name);
    }

    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
        visit::visit_expr_struct(self, e);
        let words = || Words::of(e.fields.to_token_stream());
        match e.path.segments.last().map(|segment| segment.ident.to_string()).as_deref() {
            Some("MouseWheel") if !holds_view_key(e.fields.iter().map(|field| &field.expr)) => self.turn_wheel(e.path.span()),
            Some("Key") if !words().has("Key") || leaves(&words()) => self.lose_focus(),
            Some("PointerButton") => self.lose_focus(),
            _ => {}
        }
    }

    // A test that reads the focused field after the wheel checks which one of the two steps.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        // `harness(scoped_root)` or `harness(Rig::scoped)` can call the function.
        let runs = |name: &syn::Ident| self.helpers.get(&name.to_string()).is_some_and(|helper| helper.by_pointer);
        let Some(name) = e.path.get_ident() else {
            self.by_pointer |= e.path.segments.last().is_some_and(|name| runs(&name.ident));
            return;
        };
        match self.names.get(&name.to_string()) {
            Some(Bound::Control(control @ Control::Label(_), source)) => {
                let (control, source) = (control.clone(), source.clone());
                self.mention(&control, source);
            }
            Some(Bound::Control(Control::Param(i), source)) => {
                if self.aims {
                    self.aimed.insert(*i);
                } else if !self.finds && !self.explains {
                    self.used.insert((*i, self.reader.as_ref().or(source.as_ref()).and_then(Source::index)));
                }
            }
            Some(Bound::Outer(outer)) => {
                if self.aims {
                    self.outer_aimed.insert(outer.clone());
                } else if !self.explains {
                    self.outer_used.insert(outer.clone());
                }
            }
            Some(Bound::Saved(saved)) if self.asserts && !self.explains && !self.aims => {
                let saved = saved.clone();
                self.check_saved(&saved);
            }
            Some(Bound::Closure(closure, checks)) => {
                let (closure, checks) = (Rc::clone(closure), checks.clone());
                self.ran.push(Rc::clone(&closure));
                self.check_all(&checks);
                self.lend_closure(&closure);
            }
            None => self.by_pointer |= runs(name),
            _ => {}
        }
    }

    fn visit_lit_str(&mut self, label: &'ast syn::LitStr) {
        let text = label.value();
        // `format!("{label}: 131")` uses the parameter `label`.
        let holds = |name: &str| text.contains(&format!("{{{name}}}")) || text.contains(&format!("{{{name}:"));
        // The message of an assertion uses nothing.
        if !self.explains {
            let from = self.reader.as_ref().and_then(Source::index);
            self.use_named(holds, from);
        }
        self.mention(&Control::Label(text), None);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let name = mac.path.segments.last().map(|name| name.ident.to_string()).unwrap_or_default();
        let asserts = name.split('_').any(|word| word == "assert");
        // The arguments after these are the message of the assertion, which reads nothing.
        let checked = match name.trim_start_matches("debug_") {
            "assert" => 1,
            "assert_eq" | "assert_ne" => 2,
            _ => usize::MAX,
        };
        let outer = (self.asserts, self.explains);
        self.asserts |= asserts;
        let args = evaluated_macro_args(mac);
        // A macro with a syntax of its own can use what it names.
        if args.is_empty() && !self.explains && name != "stringify" {
            let words = Words::of(mac.tokens.clone());
            self.use_named(|name| words.has(name), None);
        }
        for (i, arg) in args.iter().enumerate() {
            self.explains |= i >= checked;
            if !(asserts && matches!(arg, Expr::Lit(_))) {
                Body::visit_expr(self, arg);
            }
        }
        (self.asserts, self.explains) = outer;
    }
}
