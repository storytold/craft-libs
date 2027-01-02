//! `contract/recursive-match`: a function that looks inside a value of an enum names every variant that holds another
//! value of that enum.
//!
//! Some enums hold themselves: a menu row can be a submenu, or another row with a key around it. A function that calls
//! itself on one of these variants and takes the rest by a wildcard arm passes over what the unnamed ones hold. The rule
//! reports the wildcard arm when a variant that holds the enum is named in no pattern of the function. A variant that the
//! function is meant to pass over gets an arm of its own, or a marker above the wildcard arm gives the reason.
//!
//! The enum is one that the file defines or imports by name. A variant holds it when a field names it directly, as in
//! `Box<Self>` or `Vec<Row>`. A field whose type is a struct that holds the enum is not followed. Neither are two functions
//! that call each other, a variant that is imported without its enum, and a `match` inside a macro. An enum's name is
//! looked up in the module that the pattern names, as in `rows::Row::Group`, or else in the module around the function and
//! in the modules around that one. Where none of them has it, it is the one enum of that name in the file, and a name that
//! several enums of the file have is not known.
//!
//! A local that has the name of the function hides the function.
//!
//! A method calls itself when it is called on `self`, or, in an `impl` of the enum, on a value that the variant holds. A
//! method of the same name on anything else is another one.

use std::collections::{HashMap, HashSet};

use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Block, Expr, ExprClosure, ExprMatch, FnArg, Ident, ImplItem, Item, Macro, Member, Pat, Signature, TraitItem};

use crate::report::Finding;
use crate::rules::{is_test_attr, last_two};
use crate::test_lint::{bound_names, type_path};
use crate::time_bounds::{impl_item_attrs, item_attrs, trait_item_attrs};

use super::Cx;
use super::bindings::{Scopes, Source, matched, visit_evaluated, visit_match, visit_scopes};
use super::double_press::bare;
use super::types::{Held, Holding, definition, self_name};

/// A recursive function takes a variant that holds the enum by its wildcard arm.
pub const ID: &str = "contract/recursive-match";

/// An enum's name as a pattern writes it, and a variant.
type Variant = (String, String);

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let mut enums = Enums { include_tests: cx.include_tests, module: Some(Vec::new()), found: HashMap::new() };
    enums.visit_file(cx.file);
    let in_test = cx.file.attrs.iter().any(is_test_attr);
    let mut functions = Functions { cx, out, enums: enums.found, scopes: Vec::new(), owner: None, owner_modules: Vec::new(), in_test };
    if !functions.skipped(&cx.file.attrs) {
        functions.in_scope(Some(Vec::new()), cx.file.items.iter(), |walk| walk.visit_file(cx.file));
    }
}

/// The path of a module in the file. `None` for a module in test code or in a block, which the crate's facts leave out.
type ModulePath = Option<Vec<String>>;

/// An enum of the file: its module and its variants that hold it.
type Defined = (ModulePath, Vec<Holding>);

/// The path of the module `name` in the one at `around`.
fn child_path(around: &ModulePath, name: &Ident) -> ModulePath {
    around.as_ref().map(|around| around.iter().cloned().chain([name.to_string()]).collect())
}

/// Every enum of the file by its name, also those in test code when it is checked and those in a function.
struct Enums {
    include_tests: bool,
    /// The module around the code being read.
    module: ModulePath,
    found: HashMap<String, Vec<Defined>>,
}

impl<'ast> Visit<'ast> for Enums {
    fn visit_item(&mut self, item: &'ast Item) {
        let test = item_attrs(item).iter().any(is_test_attr);
        if test && !self.include_tests {
            return;
        }
        if let Item::Enum(_) = item
            && let Some((name, facts)) = definition(item)
        {
            self.found.entry(name).or_default().push((self.module.clone(), facts.holding));
        }
        let inside = match item {
            Item::Mod(module) if !test => child_path(&self.module, &module.ident),
            _ => None,
        };
        let around = std::mem::replace(&mut self.module, inside);
        visit::visit_item(self, item);
        self.module = around;
    }
}

/// The enums that a module or a block declares.
struct Scope {
    /// The path of the module; `None` for a block too.
    module: ModulePath,
    enums: HashMap<String, Vec<Holding>>,
}

struct Functions<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// The enums of this file, for a name that no module around the code has.
    enums: HashMap<String, Vec<Defined>>,
    /// The modules and blocks around the code being read, the innermost last.
    scopes: Vec<Scope>,
    /// The type or the trait whose functions are read.
    owner: Option<String>,
    /// The modules in front of that type's name, as the `impl` writes them.
    owner_modules: Vec<String>,
    in_test: bool,
}

impl Functions<'_, '_> {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    fn inside(&mut self, owner: Option<String>, modules: Vec<String>, walk: impl FnOnce(&mut Self)) {
        let around = (std::mem::replace(&mut self.owner, owner), std::mem::replace(&mut self.owner_modules, modules));
        walk(self);
        (self.owner, self.owner_modules) = around;
    }

    /// Reads code that sees the enums among `items`, those of the module at `module` or of a block, before those around it.
    fn in_scope<'i>(&mut self, module: ModulePath, items: impl Iterator<Item = &'i Item>, walk: impl FnOnce(&mut Self)) {
        let enums = items.filter(|item| matches!(item, Item::Enum(_)) && !self.skipped(item_attrs(item))).filter_map(definition);
        let enums = enums.map(|(name, facts)| (name, facts.holding)).collect();
        self.scopes.push(Scope { module, enums });
        walk(self);
        self.scopes.pop();
    }

    fn function(&mut self, sig: &Signature, block: &Block) {
        self.in_scope(None, items_of(block), |walk| walk.matches(sig, block));
    }

    fn matches(&mut self, sig: &Signature, block: &Block) {
        let mut body = Matches { name: &sig.ident, locals: Vec::new(), found: Vec::new() };
        for input in &sig.inputs {
            if let FnArg::Typed(input) = input {
                body.enter(&input.pat, Source::Unknown);
            }
        }
        body.visit_block(block);
        let mut named = Named(HashSet::new());
        if !body.found.is_empty() {
            named.visit_block(block);
        }
        let owner = self.owner.as_deref();
        for found in body.found {
            if let Some((wildcard, message)) = self.passed_over(&sig.ident, owner, &found, &named) {
                self.cx.flag_span(self.out, ID, ID, wildcard.pat.span(), message);
            }
        }
    }

    /// The variants that hold the enum `name`, when `path` is a path to one of its variants.
    fn holding_at(&self, path: &syn::Path, name: &str) -> &[Holding] {
        let segments: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let modules = match segments.as_slice() {
            [of, _] if of == "Self" => self.owner_modules.as_slice(),
            [modules @ .., _, _] => modules,
            _ => &[],
        };
        if modules.is_empty() { self.holding(name) } else { self.holding_in(modules, name).unwrap_or_else(|| self.holding(name)) }
    }

    /// [`Self::holding`] of the enum `name` of the file in the module that the path `modules` leads to from the code being
    /// read. A path from the crate is taken to start in this file. Paths in test code are not followed.
    fn holding_in(&self, modules: &[String], name: &str) -> Option<&[Holding]> {
        let mut at = self.scopes.iter().rev().filter(|_| !self.in_test).find_map(|scope| scope.module.clone())?;
        for module in modules {
            match module.as_str() {
                "self" => {}
                "super" => drop(at.pop()?),
                "crate" => at.clear(),
                _ => at.push(module.clone()),
            }
        }
        let at = Some(at);
        let declared = || self.enums.get(name)?.iter().find(|(module, _)| *module == at).map(|(_, holding)| holding.as_slice());
        self.known(&at, name).or_else(declared)
    }

    /// The variants of the enum `name` that hold the enum.
    fn holding(&self, name: &str) -> &[Holding] {
        for scope in self.scopes.iter().rev() {
            let declared = || scope.enums.get(name).map(Vec::as_slice);
            if let Some(holding) = self.known(&scope.module, name).or_else(declared) {
                return holding;
            }
        }
        match self.enums.get(name).map(Vec::as_slice) {
            Some([(module, holding)]) => self.known(module, name).unwrap_or(holding),
            _ => &[],
        }
    }

    /// What the crate's facts say about the enum `name` of the module at `module`.
    fn known(&self, module: &ModulePath, name: &str) -> Option<&[Holding]> {
        self.cx.types.holding(module.as_deref()?, name)
    }

    /// The wildcard arm of `found` and what is wrong with it, when the function `name` calls itself in another arm.
    fn passed_over<'m>(&self, name: &Ident, owner: Option<&str>, found: &Found<'m>, named: &Named) -> Option<(&'m Arm, String)> {
        let arms = &found.of.arms;
        let wildcard = arms.iter().find(|arm| arm.guard.is_none() && takes_all(&arm.pat))?;
        let enum_of = |written: &str| if written == "Self" { owner.map(str::to_owned) } else { Some(written.to_owned()) };
        for arm in arms {
            let mut variants = Vec::new();
            alternatives(&arm.pat, &mut variants);
            for path in variants {
                let Some((written, variant)) = last_two(path) else { continue };
                let Some(of) = enum_of(&written) else { continue };
                let holding = self.holding_at(path, &of);
                if !holding.iter().any(|held| held.variant == variant) {
                    continue;
                }
                let names = |held: &str| named.0.iter().any(|(written, variant)| variant == held && enum_of(written).as_deref() == Some(of.as_str()));
                let passed = holding.iter().map(|held| &held.variant).filter(|held| !names(held));
                let missing: Vec<String> = passed.map(|held| format!("`{of}::{held}`")).collect();
                if missing.is_empty() {
                    continue;
                }
                let held = if found.hidden { vec![(name.to_string(), None)] } else { Vec::new() };
                let calls = Calls { name, owner, of: &of, holding, held, found: false };
                if !calls.in_arm(arm) {
                    continue;
                }
                let message = format!(
                    "`{name}` calls itself on what `{of}::{variant}` holds, and this arm takes {}, which can hold a `{of}` too; \
                     name every such variant, or give the reason in a marker above this arm",
                    missing.join(", ")
                );
                return Some((wildcard, message));
            }
        }
        None
    }
}

impl<'ast> Visit<'ast> for Functions<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let test = item_attrs(item).iter().any(is_test_attr);
        if test && !self.cx.include_tests {
            return;
        }
        let owner = match item {
            Item::Impl(block) => self_name(block),
            Item::Trait(item) => Some(item.ident.to_string()),
            _ => None,
        };
        let modules = if let Item::Impl(block) = item { type_path(&block.self_ty).unwrap_or_default() } else { Vec::new() };
        let modules = modules.split_last().map(|(_, modules)| modules.to_vec()).unwrap_or_default();
        let around = self.in_test;
        self.in_test |= test;
        self.inside(owner, modules, |walk| visit::visit_item(walk, item));
        self.in_test = around;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let Some((_, items)) = &module.content else { return };
        let path = self.scopes.last().filter(|_| !self.in_test).and_then(|around| child_path(&around.module, &module.ident));
        self.in_scope(path, items.iter(), |walk| visit::visit_item_mod(walk, module));
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.in_scope(None, items_of(block), |walk| visit::visit_block(walk, block));
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.function(&function.sig, &function.block);
        visit::visit_item_fn(self, function);
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if !self.skipped(impl_item_attrs(item)) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if !self.skipped(trait_item_attrs(item)) {
            visit::visit_trait_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        self.function(&method.sig, &method.block);
        visit::visit_impl_item_fn(self, method);
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        if let Some(block) = &method.default {
            self.function(&method.sig, block);
        }
        visit::visit_trait_item_fn(self, method);
    }
}

/// The items declared in `block`.
fn items_of(block: &Block) -> impl Iterator<Item = &Item> {
    block.stmts.iter().filter_map(|statement| if let syn::Stmt::Item(item) = statement { Some(item) } else { None })
}

/// A `match` of a function.
struct Found<'ast> {
    of: &'ast ExprMatch,
    /// A local around the `match` has the name of the function.
    hidden: bool,
}

/// Finds every `match` of the function `name`, without those of the functions inside it.
struct Matches<'n, 'ast> {
    name: &'n Ident,
    /// Whether each parameter and local around the code being read has the name of the function.
    locals: Vec<bool>,
    found: Vec<Found<'ast>>,
}

impl Scopes for Matches<'_, '_> {
    fn bound(&self) -> usize {
        self.locals.len()
    }

    fn release(&mut self, len: usize) {
        self.locals.truncate(len);
    }

    fn enter(&mut self, pat: &Pat, _: Source<'_>) {
        self.locals.extend(bound_names(pat).into_iter().map(|name| name == self.name));
    }
}

impl<'ast> Visit<'ast> for Matches<'_, 'ast> {
    visit_scopes!('ast);

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.found.push(Found { of: e, hidden: self.locals.contains(&true) });
        visit_match(self, e);
    }
}

/// The variants that the patterns of a function name, also in `if let` and `matches!`.
struct Named(HashSet<Variant>);

impl<'ast> Visit<'ast> for Named {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_pat(&mut self, pat: &'ast Pat) {
        let mut variants = Vec::new();
        alternatives(pat, &mut variants);
        self.0.extend(variants.into_iter().filter_map(last_two));
        visit::visit_pat(self, pat);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.is_ident("matches")
            && let Ok((_, pat, _)) = mac.parse_body_with(matched)
        {
            Named::visit_pat(self, &pat);
        }
    }
}

/// Adds the paths of the variants that `pat` itself stands for, without those of the patterns in its fields.
fn alternatives<'p>(pat: &'p Pat, out: &mut Vec<&'p syn::Path>) {
    match pat {
        Pat::Or(any) => any.cases.iter().for_each(|case| alternatives(case, out)),
        Pat::Paren(inner) => alternatives(&inner.pat, out),
        Pat::Reference(inner) => alternatives(&inner.pat, out),
        Pat::Ident(bound) => {
            if let Some((_, inner)) = &bound.subpat {
                alternatives(inner, out);
            }
        }
        Pat::TupleStruct(variant) => out.push(&variant.path),
        Pat::Struct(variant) => out.push(&variant.path),
        Pat::Path(variant) => out.push(&variant.path),
        _ => {}
    }
}

/// Whether `pat` takes every value: `_`, or a name that it binds, also behind `&` or after `name @`. A name that starts with
/// a capital letter is a constant or an imported variant.
fn takes_all(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) => true,
        Pat::Ident(bound) => match &bound.subpat {
            Some((_, inner)) => takes_all(inner),
            None => !bound.ident.to_string().starts_with(char::is_uppercase),
        },
        Pat::Reference(inner) => takes_all(&inner.pat),
        Pat::Paren(inner) => takes_all(&inner.pat),
        Pat::Or(any) => any.cases.iter().any(takes_all),
        _ => false,
    }
}

/// Whether the parameter at `parameter` of a closure is a value out of what the method `method` is called on. The first
/// parameter of a fold is the result so far, and the one of a scan is its state.
fn takes_inner(method: &Ident, parameter: usize) -> bool {
    let folds = ["fold", "rfold", "try_fold", "try_rfold", "scan"].iter().any(|fold| method == fold);
    !folds || parameter == 1
}

/// Looks for a call of the function `name` in an arm.
struct Calls<'a> {
    name: &'a Ident,
    /// The type of a method; `None` for a function outside an `impl`.
    owner: Option<&'a str>,
    /// The enum that the arm matches.
    of: &'a str,
    holding: &'a [Holding],
    /// The names that are bound around the code being read, the innermost last, and how each leads to values of the enum.
    /// `None` for a name of something else.
    held: Vec<(String, Option<Held>)>,
    found: bool,
}

impl Calls<'_> {
    /// Whether `arm`, which matches a value of the enum, calls the function or passes it on as a value.
    fn in_arm(mut self, arm: &Arm) -> bool {
        self.bind(&arm.pat, Some(Held::One));
        self.visit_arm(arm);
        self.found
    }

    /// Adds the names of `pat`, which matches `held`. Each one hides an earlier name, also when what it holds is not known.
    fn bind(&mut self, pat: &Pat, held: Option<Held>) {
        self.held.extend(bound_names(pat).into_iter().map(|name| (name.to_string(), None)));
        if let Some(held) = held {
            self.note(pat, held);
        }
    }

    /// Notes the names that `pat` gives to values of the enum, when it matches `held`.
    fn note(&mut self, pat: &Pat, held: Held) {
        match pat {
            Pat::Ident(bound) => {
                self.held.push((bound.ident.to_string(), Some(held)));
                if let Some((_, inner)) = &bound.subpat {
                    self.note(inner, held);
                }
            }
            Pat::Or(any) => any.cases.iter().for_each(|case| self.note(case, held)),
            Pat::Paren(inner) => self.note(&inner.pat, held),
            Pat::Reference(inner) => self.note(&inner.pat, held),
            Pat::Type(inner) => self.note(&inner.pat, held),
            // The first of a pair that counts is the position.
            Pat::Tuple(parts) => {
                let values = parts.elems.iter().skip(usize::from(held == Held::Counted));
                values.for_each(|part| self.note(part, Held::One));
            }
            Pat::Slice(parts) => parts.elems.iter().for_each(|part| self.note(part, held.inside())),
            Pat::TupleStruct(variant) => match self.fields(&variant.path) {
                Some(Holding { len, fields, .. }) => {
                    let rest = variant.elems.iter().position(|part| matches!(part, Pat::Rest(_)));
                    for (at, part) in variant.elems.iter().enumerate() {
                        let after = rest.filter(|rest| at > *rest).and_then(|_| (len + at).checked_sub(variant.elems.len()));
                        self.note_field(part, &after.unwrap_or(at).to_string(), fields);
                    }
                }
                None if variant.path.is_ident("Some") || variant.path.is_ident("Ok") => {
                    variant.elems.iter().for_each(|part| self.note(part, held.inside()));
                }
                None => {}
            },
            Pat::Struct(variant) => {
                if let Some(Holding { fields, .. }) = self.fields(&variant.path) {
                    for field in &variant.fields {
                        let name = match &field.member {
                            Member::Named(name) => name.to_string(),
                            Member::Unnamed(at) => at.index.to_string(),
                        };
                        self.note_field(&field.pat, &name, fields);
                    }
                }
            }
            _ => {}
        }
    }

    fn note_field(&mut self, pat: &Pat, name: &str, fields: &[(String, Held)]) {
        if let Some((_, held)) = fields.iter().find(|(field, _)| field == name) {
            self.note(pat, *held);
        }
    }

    /// The entry of [`Self::held`] that `name` stands for; `None` when no local has the name.
    fn local(&self, name: &Ident) -> Option<&(String, Option<Held>)> {
        self.held.iter().rev().find(|(local, _)| name == local)
    }
}

impl<'a> Calls<'a> {
    /// Reads a closure that the method `method`, called on `receiver`, takes as an argument.
    fn callback(&mut self, receiver: Option<Held>, method: &Ident, closure: &ExprClosure) {
        let around = self.held.len();
        for (at, input) in closure.inputs.iter().enumerate() {
            let held = receiver.filter(|_| takes_inner(method, at));
            self.bind(input, held.map(Held::inside));
        }
        visit::visit_expr_closure(self, closure);
        self.held.truncate(around);
    }

    /// The variant of the enum that a pattern with this path matches, when it holds the enum.
    fn fields(&self, path: &syn::Path) -> Option<&'a Holding> {
        let (of, variant) = last_two(path)?;
        let same = of == self.of || (of == "Self" && self.owner == Some(self.of));
        self.holding.iter().find(|held| same && held.variant == variant)
    }

    /// How `expr` leads to values of the enum, when it starts at a name of [`Self::held`].
    fn held(&self, expr: &Expr) -> Option<Held> {
        match bare(expr) {
            Expr::Path(local) => self.local(local.path.get_ident()?)?.1,
            Expr::Index(at) => self.held(&at.expr).map(|_| if matches!(&*at.index, Expr::Range(_)) { Held::Within } else { Held::One }),
            Expr::Try(inner) => self.held(&inner.expr).map(Held::inside),
            Expr::MethodCall(call) => {
                let held = self.held(&call.receiver)?;
                match call.method.to_string().as_str() {
                    "as_ref" | "as_mut" | "as_deref" | "as_deref_mut" | "borrow" | "clone" => Some(held),
                    "enumerate" => Some(Held::Counted),
                    "iter" | "iter_mut" | "into_iter" | "rev" | "skip" | "take" | "filter" | "first" | "last" | "get" | "next" | "as_slice"
                    | "to_vec" => Some(if held == Held::Counted { held } else { Held::Within }),
                    "unwrap" | "expect" => Some(held.inside()),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

impl Scopes for Calls<'_> {
    fn bound(&self) -> usize {
        self.held.len()
    }

    fn release(&mut self, len: usize) {
        self.held.truncate(len);
    }

    fn enter(&mut self, pat: &Pat, source: Source<'_>) {
        let held = match source {
            Source::Value(value) => self.held(value),
            Source::Item(items) => self.held(items).map(Held::inside),
            Source::Unknown => None,
        };
        self.bind(pat, held);
    }
}

impl<'ast> Visit<'ast> for Calls<'_> {
    visit_scopes!('ast);

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let segments: Vec<&Ident> = e.path.segments.iter().map(|segment| &segment.ident).collect();
        self.found |= match (segments.as_slice(), self.owner) {
            ([name], None) => *name == self.name && self.local(name).is_none(),
            ([module, name], None) => *module == "self" && *name == self.name,
            ([.., of, name], Some(owner)) => *name == self.name && (*of == "Self" || *of == owner),
            _ => false,
        };
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        let held = self.held(&e.receiver);
        if e.method == *self.name {
            let on_self = matches!(bare(&e.receiver), Expr::Path(receiver) if receiver.path.is_ident("self"));
            self.found |= self.owner.is_some() && on_self || self.owner == Some(self.of) && held == Some(Held::One);
        }
        self.visit_expr(&e.receiver);
        if let Some(args) = &e.turbofish {
            self.visit_angle_bracketed_generic_arguments(args);
        }
        for arg in &e.args {
            if let Expr::Closure(closure) = arg {
                self.callback(held, &e.method, closure);
            } else {
                self.visit_expr(arg);
            }
        }
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        visit_match(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        visit_evaluated(self, mac);
    }
}
