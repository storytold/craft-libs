//! `test/wheel-focus`: a wheel turned over one number field while another one still has the focus.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use proc_macro2::Span;
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, FnArg, Item, Lit, Macro, Member, Pat, Signature, Token, Type};

use super::{WHEEL_FOCUS, Words, finding, macro_args, peel};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// The functions of a file by name, and what its test code does with the wheel.
pub(super) struct WheelFocus {
    helpers: HashMap<String, Rc<Helper>>,
    turns: Vec<Turn>,
    /// The labels that the file's tests type a number into or read one from.
    fields: HashSet<String>,
    /// Whether a test of the file sets `pointer_scoped_field_wheel(..)`, with which the wheel goes by the pointer.
    by_pointer: bool,
}

/// A wheel turned over the control `over` while the field `focused` has the focus.
struct Turn {
    focused: String,
    over: String,
    span: Span,
}

/// A control, as a test finds it.
#[derive(Clone, PartialEq, Eq)]
enum Control {
    Label(String),
    /// What a helper function takes as this argument, a receiver not counted.
    Param(usize),
}

/// What a call of a function or closure leaves behind.
#[derive(Default, PartialEq, Eq)]
struct Helper {
    /// The fixture it leaves so, by the name it has in the body.
    host: Option<String>,
    /// Whether it can move the focus.
    moves_focus: bool,
    /// What it leaves focused, and whether it typed there.
    focus: Option<(Control, bool)>,
    /// Whether the body holds a number that it typed there.
    number: bool,
    /// Whether it moves the pointer, and where it leaves it.
    moves_pointer: bool,
    pointer: Option<Control>,
    /// The wheel it turns before it moves the focus: over a control, or where the pointer was.
    wheel: Option<Option<Control>>,
}

/// A name in scope.
#[derive(Clone)]
enum Bound {
    Control(Control),
    Closure(Rc<Helper>),
    /// A `&mut` reference, such as the fixture that a helper takes.
    Mutable,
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
        let mut by_pointer = false;
        for _ in 0..ROUNDS {
            let mut next: HashMap<String, Rc<Helper>> = HashMap::new();
            for (sig, block) in &functions.0 {
                let mut body = Body::new(&helpers, params(sig));
                body.visit_block(block);
                by_pointer |= body.by_pointer;
                let helper = Rc::new(body.helper());
                next.entry(sig.ident.to_string())
                    .and_modify(|known| {
                        // A call does not tell which one of two functions with the same name it runs.
                        if *known != helper {
                            *known = Rc::new(Helper { moves_focus: true, moves_pointer: true, ..Helper::default() });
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
        Self { helpers, turns: Vec::new(), fields: HashSet::new(), by_pointer }
    }

    /// Reads one function of test code.
    pub(super) fn function(&mut self, sig: &Signature, block: &Block) {
        let mut body = Body::new(&self.helpers, params(sig));
        body.visit_block(block);
        body.report();
        let Body { turns, fields, .. } = body;
        self.turns.extend(turns);
        self.fields.extend(fields);
    }

    pub(super) fn findings(self) -> Vec<Finding> {
        let Self { turns, fields, by_pointer, .. } = self;
        // A text field does not take the wheel.
        let turned = turns.into_iter().filter(|turn| !by_pointer && fields.contains(&turn.focused) && fields.contains(&turn.over));
        turned
            .map(|Turn { focused, over, span }| {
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
    let bound = match ty {
        Some(Type::Reference(r)) if r.mutability.is_some() => Bound::Mutable,
        Some(ty) => {
            let words = Words::of(ty.to_token_stream());
            let control = ["str", "String", "Target", "Pos2", "Rect"].iter().any(|name| words.has(name));
            if control { Bound::Control(Control::Param(i)) } else { Bound::Other }
        }
        None => Bound::Control(Control::Param(i)),
    };
    (bound_name(pat).unwrap_or_default(), bound)
}

/// The focus and the pointer of the fixture that the test drove last, at one point of a function.
#[derive(Clone, Default)]
struct State {
    /// The local or field that holds the fixture: `h` in `h.fixture.click(..)`.
    host: Option<String>,
    focus: Option<Control>,
    /// Whether the test typed into the focused control, which makes it a field, and whether that was a number.
    typed: bool,
    number: bool,
    pointer: Option<Control>,
}

impl State {
    /// What holds after either one of two branches.
    fn merge(self, other: Self) -> Self {
        if self.host != other.host {
            return Self::default();
        }
        let focus = self.focus.filter(|focus| other.focus.as_ref() == Some(focus));
        let pointer = self.pointer.filter(|at| other.pointer.as_ref() == Some(at));
        let typed = focus.is_some() && self.typed && other.typed;
        Self { host: self.host, focus, typed, number: typed && self.number && other.number, pointer }
    }
}

struct Body<'h> {
    helpers: &'h HashMap<String, Rc<Helper>>,
    names: HashMap<String, Bound>,
    state: State,
    /// The fixture that the call around the current node drives.
    host: Option<String>,
    /// The locals that the code gave another value so far.
    assigned: Vec<String>,
    moves_focus: bool,
    moves_pointer: bool,
    wheel: Option<Option<Control>>,
    /// Whether `wheel` went to a fixture, and was not only built.
    wheel_sent: bool,
    /// The turns since the focus moved last, while the test has not read the focused field since.
    pending: Vec<Turn>,
    by_pointer: bool,
    turns: Vec<Turn>,
    fields: HashSet<String>,
}

impl<'h> Body<'h> {
    fn new(helpers: &'h HashMap<String, Rc<Helper>>, names: Vec<(String, Bound)>) -> Self {
        Self {
            helpers,
            names: names.into_iter().collect(),
            state: State::default(),
            host: None,
            assigned: Vec::new(),
            moves_focus: false,
            moves_pointer: false,
            wheel: None,
            wheel_sent: false,
            pending: Vec::new(),
            by_pointer: false,
            turns: Vec::new(),
            fields: HashSet::new(),
        }
    }

    fn helper(self) -> Helper {
        let State { host, focus, typed, number, pointer } = self.state;
        // `fn notch() -> Event` only builds a wheel, for the fixture of its caller. A body with a fixture keeps such an event
        // in a local, and when it sends that is not known.
        let wheel = self.wheel.filter(|_| self.wheel_sent || host.is_none());
        Helper {
            host,
            moves_focus: self.moves_focus,
            focus: focus.map(|focus| (focus, typed)),
            number,
            moves_pointer: self.moves_pointer,
            pointer,
            wheel,
        }
    }

    /// Whether the event at the current node is only built, after the test drove a fixture: `let notch = wheel_lines(1.0);`.
    fn only_built(&self) -> bool {
        self.host.is_none() && self.state.host.is_some()
    }

    /// Keeps the pending turns as findings: the test moves on without reading the focused field.
    fn report(&mut self) {
        self.turns.append(&mut self.pending);
    }

    /// Forgets the state of another fixture than the one that the current call drives.
    fn turn_to_host(&mut self) {
        if self.state.host != self.host {
            self.state = State { host: self.host.clone(), ..State::default() };
        }
    }

    fn focus(&mut self, focus: Option<Control>) {
        // After Tab or Escape, a test can still read the field that had the focus.
        if focus.is_some() {
            self.report();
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
        if !self.moves_focus && !self.wheel_sent && (self.state.pointer.is_some() || !self.moves_pointer) {
            self.wheel = Some(self.state.pointer.clone());
            self.wheel_sent = self.host.is_some();
        }
        if let State { focus: Some(Control::Label(focused)), typed: true, pointer: Some(Control::Label(over)), .. } = &self.state
            && focused != over
            && self.pending.iter().all(|turn| turn.focused != *focused || turn.over != *over)
        {
            self.pending.push(Turn { focused: focused.clone(), over: over.clone(), span });
        }
    }

    /// The control that an expression finds or is made from: `h.target("Width").center()`.
    fn control(&self, expr: &Expr) -> Option<Control> {
        let lookup = |name: &syn::Ident, args: &Punctuated<Expr, Token![,]>| {
            let name = name.to_string();
            let finds = |word: &str| matches!(word, "label" | "target" | "field" | "find" | "named" | "input" | "number" | "rect");
            if !name.split('_').any(finds) {
                return None;
            }
            let mut found = args.iter().filter_map(|arg| self.control(arg));
            found.next().filter(|_| found.next().is_none())
        };
        match peel(expr) {
            Expr::Lit(syn::ExprLit { lit: Lit::Str(label), .. }) => Some(Control::Label(label.value())),
            Expr::Path(p) => match self.names.get(&p.path.get_ident()?.to_string())? {
                Bound::Control(control) => Some(control.clone()),
                _ => None,
            },
            Expr::Field(f) => self.control(&f.base),
            Expr::Try(t) => self.control(&t.expr),
            // A point beside the center: `field.center() + vec2(2.0, 0.0)`.
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_) | BinOp::Sub(_)) => self.control(&b.left),
            Expr::MethodCall(m) if m.args.is_empty() || matches!(m.method.to_string().as_str(), "expect" | "unwrap_or_else") => {
                self.control(&m.receiver)
            }
            Expr::MethodCall(m) => lookup(&m.method, &m.args),
            Expr::Call(c) => match &*c.func {
                Expr::Path(p) => lookup(&p.path.segments.last()?.ident, &c.args),
                _ => None,
            },
            _ => None,
        }
    }

    fn known(&self, name: &str, method: bool) -> Option<Rc<Helper>> {
        match self.names.get(name) {
            Some(Bound::Closure(helper)) if !method => Some(Rc::clone(helper)),
            _ => self.helpers.get(name).cloned(),
        }
    }

    /// Follows the call of a function (`method` false) or a method.
    fn call(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>, method: bool, span: Span) {
        let helper = self.known(name, method);
        let words = Words::of(args.to_token_stream());
        let number = words.strings.iter().any(|text| is_number(text));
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
        let moves_focus = match &helper {
            Some(helper) => helper.moves_focus,
            None => clicks,
        };
        if moves_focus && !args.is_empty() {
            // The name of the field to focus next does not read the field.
            self.report();
        }
        args.iter().for_each(|arg| self.visit_expr(arg));
        if name == "number"
            && let Some(Control::Label(label)) = args.iter().find_map(|arg| self.control(arg))
        {
            self.fields.insert(label);
        }
        if let Some(helper) = helper {
            let resolve = |control: &Control| match control {
                Control::Label(_) => Some(control.clone()),
                Control::Param(i) => args.get(*i).and_then(|arg| self.control(arg)),
            };
            let (over, focus) = (helper.wheel.as_ref().map(|over| over.as_ref().map(resolve)), helper.focus.as_ref());
            let focus = focus.and_then(|(focus, typed)| Some((resolve(focus)?, *typed)));
            let pointer = helper.pointer.as_ref().and_then(resolve);
            if let Some(over) = over {
                if let Some(over) = over {
                    self.point(over);
                }
                if !skips_fields(&words) {
                    self.turn_wheel(span);
                }
            }
            if helper.moves_focus {
                let (focus, typed) = focus.unzip();
                self.focus(focus);
                if typed == Some(true) {
                    self.typed(number || helper.number);
                }
            }
            if helper.moves_pointer {
                self.point(pointer);
            }
            return;
        }
        let first = || args.iter().find_map(|arg| self.control(arg));
        if clicks {
            let control = first();
            self.focus(control.clone());
            self.point(control);
        } else if matches!(name, "type_text" | "type_key" | "Text" | "Paste") {
            if leaves(&words) {
                self.lose_focus();
            } else {
                self.typed(number);
            }
        } else if matches!(name, "moved" | "pointer_moved" | "PointerMoved" | "hover" | "hover_at") {
            let control = first();
            self.point(control);
        } else if matches!(name, "wheel" | "wheel_lines" | "trackpad") {
            if !skips_fields(&words) {
                self.turn_wheel(span);
            }
        } else if name == "gone" {
            self.point(None);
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
            Expr::Path(p) => p.path.get_ident().is_some_and(|name| matches!(self.names.get(&name.to_string()), Some(Bound::Mutable))),
            _ => false,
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
        body.names.clone_from(&self.names);
        // An outer parameter has no place in the closure's arguments.
        body.names.values_mut().filter(|bound| matches!(bound, Bound::Control(Control::Param(_)))).for_each(|bound| *bound = Bound::Other);
        for (i, pat) in e.inputs.iter().enumerate() {
            let (pat, ty) = match pat {
                Pat::Type(typed) => (&*typed.pat, Some(&*typed.ty)),
                pat => (pat, None),
            };
            let (_, bound) = param(i, pat, ty);
            body.bind(pat, bound);
        }
        body.visit_expr(&e.body);
        body.report();
        self.turns.append(&mut body.turns);
        self.fields.extend(std::mem::take(&mut body.fields));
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

    /// What a local with the value `init` is bound to.
    fn bound(&self, init: &Expr) -> Bound {
        if self.lends(init) { Bound::Mutable } else { self.control(init).map_or(Bound::Other, Bound::Control) }
    }

    /// Runs `read` on a call that drives the fixture `host`, or on one inside the call around it.
    fn driving(&mut self, host: Option<String>, read: impl FnOnce(&mut Self)) {
        let outer = self.host.clone();
        if host.is_some() {
            self.host = host;
        }
        read(self);
        self.host = outer;
    }

    /// Runs `read` on a branch that may not run.
    fn branch(&mut self, read: impl FnOnce(&mut Self)) -> State {
        let before = self.state.clone();
        self.scope(read);
        std::mem::replace(&mut self.state, before)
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

/// Whether a wheel holds Alt, Control or Command, with which it goes to the view under the pointer.
fn skips_fields(words: &Words) -> bool {
    ["ALT", "CTRL", "COMMAND", "MAC_CMD", "alt", "ctrl", "command", "mac_cmd"].iter().any(|name| words.has(name))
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
                    Bound::Closure(Rc::new(self.closure(closure)))
                } else {
                    self.visit_expr(&init.expr);
                    self.bound(&init.expr)
                };
                if let Some((_, diverges)) = &init.diverge {
                    self.branch(|body| body.visit_expr(diverges));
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
        let mut then = State::default();
        // `if let` binds names for the first branch only.
        self.scope(|body| {
            body.visit_expr(&e.cond);
            then = body.branch(|body| body.visit_block(&e.then_branch));
        });
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
        self.state = then.merge(self.state.clone());
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        self.visit_expr(&e.expr);
        let after = e.arms.iter().map(|arm| {
            self.branch(|body| {
                body.bind(&arm.pat, Bound::Other);
                visit::visit_arm(body, arm);
            })
        });
        if let Some(state) = after.reduce(State::merge) {
            self.state = state;
        }
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        let after = self.branch(|body| {
            body.bind(&e.pat, Bound::Other);
            body.visit_block(&e.body);
        });
        self.state = after.merge(self.state.clone());
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        let after = self.branch(|body| visit::visit_expr_while(body, e));
        self.state = after.merge(self.state.clone());
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        // A closure that a call takes runs in the call, or not at all.
        if self.closure(e).moves_focus {
            self.lose_focus();
        }
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        match &*e.func {
            Expr::Path(p) => {
                if let Some(name) = p.path.segments.last() {
                    let name = name.ident.to_string();
                    // `type_into(&mut fixture, "Width", "1")`, or a closure that holds the fixture.
                    let lent = e.args.iter().find(|arg| self.lends(arg)).and_then(host_of);
                    let host = lent.or_else(|| match self.names.get(&name) {
                        Some(Bound::Closure(helper)) => helper.host.clone(),
                        _ => None,
                    });
                    self.driving(host, |body| body.call(&name, &e.args, false, e.span()));
                }
            }
            _ => visit::visit_expr_call(self, e),
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        self.visit_expr(&e.receiver);
        self.by_pointer |= e.method == "pointer_scoped_field_wheel";
        self.driving(host_of(&e.receiver), |body| body.call(&e.method.to_string(), &e.args, true, e.method.span()));
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        let Expr::Path(p) = &*e.left else { return };
        let Some(name) = p.path.get_ident().map(ToString::to_string) else { return };
        // `h = harness();` is another fixture.
        if self.state.host.as_deref().map(local_of) == Some(name.as_str()) {
            self.state = State::default();
        }
        let bound = self.bound(&e.right);
        self.names.insert(name.clone(), bound);
        self.assigned.push(name);
    }

    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
        visit::visit_expr_struct(self, e);
        let words = || Words::of(e.fields.to_token_stream());
        match e.path.segments.last().map(|segment| segment.ident.to_string()).as_deref() {
            Some("MouseWheel") if !skips_fields(&words()) => self.turn_wheel(e.path.span()),
            Some("Key") if !words().has("Key") || leaves(&words()) => self.lose_focus(),
            Some("PointerButton") => self.lose_focus(),
            _ => {}
        }
    }

    // A test that reads the focused field after the wheel checks which one of the two steps.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(name) = e.path.get_ident()
            && let Some(Bound::Control(Control::Label(label))) = self.names.get(&name.to_string())
        {
            self.pending.retain(|turn| turn.focused != *label);
        }
    }

    fn visit_lit_str(&mut self, label: &'ast syn::LitStr) {
        let label = label.value();
        self.pending.retain(|turn| turn.focused != label);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let asserts = mac.path.segments.last().is_some_and(|name| name.ident.to_string().split('_').any(|word| word == "assert"));
        for arg in macro_args(mac) {
            // The message of an assertion reads nothing.
            if !(asserts && matches!(arg, Expr::Lit(_))) {
                Body::visit_expr(self, &arg);
            }
        }
    }
}
