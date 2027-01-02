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
//! that call each other, a variant that is imported without its enum, and a `match` inside a macro.
//!
//! A method calls itself when it is called on `self`, or, in an `impl` of the enum, on a value that the variant holds. A
//! method of the same name on anything else is another one.

use std::collections::{HashMap, HashSet};

use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Block, Expr, ExprMatch, Ident, Item, Macro, Member, Pat, Token};

use crate::report::Finding;
use crate::rules::{is_test_attr, last_two};
use crate::test_lint::{bound_names, evaluated_macro_args};
use crate::time_bounds::item_attrs;

use super::Cx;
use super::double_press::bare;
use super::types::{Held, Holding, definition, self_name};

/// A recursive function takes a variant that holds the enum by its wildcard arm.
pub const ID: &str = "contract/recursive-match";

/// An enum's name as a pattern writes it, and a variant.
type Variant = (String, String);

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let mut enums = Enums { include_tests: cx.include_tests, holding: HashMap::new() };
    enums.visit_file(cx.file);
    let in_test = cx.file.attrs.iter().any(is_test_attr);
    let mut functions = Functions { cx, out, enums: enums.holding, scopes: Vec::new(), owner: None, in_test };
    if !functions.skipped(&cx.file.attrs) {
        functions.visit_file(cx.file);
    }
}

/// The enums of the file that hold themselves, also those in test code when it is checked and those in a function.
struct Enums {
    include_tests: bool,
    holding: HashMap<String, Vec<Holding>>,
}

impl<'ast> Visit<'ast> for Enums {
    fn visit_item(&mut self, item: &'ast Item) {
        if !self.include_tests && item_attrs(item).iter().any(is_test_attr) {
            return;
        }
        if let Item::Enum(_) = item
            && let Some((name, facts)) = definition(item)
        {
            self.holding.insert(name, facts.holding);
        }
        visit::visit_item(self, item);
    }
}

struct Functions<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// What the enums of this file hold, for a name that the crate's facts do not define.
    enums: HashMap<String, Vec<Holding>>,
    /// What the enums of each test module and block around the code being read hold, the innermost last.
    scopes: Vec<HashMap<String, Vec<Holding>>>,
    /// The type or the trait whose functions are read.
    owner: Option<String>,
    in_test: bool,
}

impl Functions<'_, '_> {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    fn inside(&mut self, owner: Option<String>, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.owner, owner);
        walk(self);
        self.owner = around;
    }

    /// Reads code that sees the enums among `items` before those of the file.
    fn in_scope<'i>(&mut self, items: impl Iterator<Item = &'i Item>, walk: impl FnOnce(&mut Self)) {
        let enums = items.filter(|item| matches!(item, Item::Enum(_)) && !self.skipped(item_attrs(item))).filter_map(definition);
        let scope = enums.map(|(name, facts)| (name, facts.holding)).collect();
        self.scopes.push(scope);
        walk(self);
        self.scopes.pop();
    }

    fn function(&mut self, name: &Ident, block: &Block) {
        self.in_scope(items_of(block), |walk| walk.matches(name, block));
    }

    fn matches(&mut self, name: &Ident, block: &Block) {
        let mut body = Matches(Vec::new());
        body.visit_block(block);
        let mut named = Named(HashSet::new());
        if !body.0.is_empty() {
            named.visit_block(block);
        }
        let owner = self.owner.as_deref();
        for found in body.0 {
            if let Some((wildcard, message)) = self.passed_over(name, owner, found, &named) {
                self.cx.flag_span(self.out, ID, ID, wildcard.pat.span(), message);
            }
        }
    }

    /// The variants of the enum `name` that hold the enum.
    fn holding(&self, name: &str) -> &[Holding] {
        let near = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        let known = || self.cx.types.get(name).filter(|facts| facts.defined).map(|facts| &facts.holding);
        near.or_else(known).or_else(|| self.enums.get(name)).map(Vec::as_slice).unwrap_or_default()
    }

    /// The wildcard arm of `found` and what is wrong with it, when the function `name` calls itself in another arm.
    fn passed_over<'m>(&self, name: &Ident, owner: Option<&str>, found: &'m ExprMatch, named: &Named) -> Option<(&'m Arm, String)> {
        let wildcard = found.arms.iter().find(|arm| arm.guard.is_none() && takes_all(&arm.pat))?;
        let enum_of = |written: &str| if written == "Self" { owner.map(str::to_owned) } else { Some(written.to_owned()) };
        for arm in &found.arms {
            let mut variants = Vec::new();
            alternatives(&arm.pat, &mut variants);
            for (written, variant) in variants {
                let Some(of) = enum_of(&written) else { continue };
                let holding = self.holding(&of);
                if !holding.iter().any(|held| held.variant == variant) {
                    continue;
                }
                let names = |held: &str| named.0.iter().any(|(written, variant)| variant == held && enum_of(written).as_deref() == Some(of.as_str()));
                let passed = holding.iter().map(|held| &held.variant).filter(|held| !names(held));
                let missing: Vec<String> = passed.map(|held| format!("`{of}::{held}`")).collect();
                if missing.is_empty() || !calls(arm, name, owner, &of, holding) {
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
        let around = self.in_test;
        self.in_test |= test;
        self.inside(owner, |walk| visit::visit_item(walk, item));
        self.in_test = around;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if self.in_test
            && let Some((_, items)) = &module.content
        {
            self.in_scope(items.iter(), |walk| visit::visit_item_mod(walk, module));
        } else {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.in_scope(items_of(block), |walk| visit::visit_block(walk, block));
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.function(&function.sig.ident, &function.block);
        visit::visit_item_fn(self, function);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if !self.skipped(&method.attrs) {
            self.function(&method.sig.ident, &method.block);
            visit::visit_impl_item_fn(self, method);
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        if !self.skipped(&method.attrs) {
            if let Some(block) = &method.default {
                self.function(&method.sig.ident, block);
            }
            visit::visit_trait_item_fn(self, method);
        }
    }
}

/// The items declared in `block`.
fn items_of(block: &Block) -> impl Iterator<Item = &Item> {
    block.stmts.iter().filter_map(|statement| if let syn::Stmt::Item(item) = statement { Some(item) } else { None })
}

/// Every `match` of a function, without those of the functions inside it.
struct Matches<'ast>(Vec<&'ast ExprMatch>);

impl<'ast> Visit<'ast> for Matches<'ast> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_match(&mut self, found: &'ast ExprMatch) {
        self.0.push(found);
        visit::visit_expr_match(self, found);
    }
}

/// The variants that the patterns of a function name, also in `if let` and `matches!`.
struct Named(HashSet<Variant>);

impl<'ast> Visit<'ast> for Named {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_pat(&mut self, pat: &'ast Pat) {
        let mut variants = Vec::new();
        alternatives(pat, &mut variants);
        self.0.extend(variants);
        visit::visit_pat(self, pat);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.is_ident("matches")
            && let Ok(pat) = mac.parse_body_with(matched_pattern)
        {
            Named::visit_pat(self, &pat);
        }
    }
}

/// The pattern of `matches!(value, pattern if guard)`.
fn matched_pattern(input: ParseStream<'_>) -> syn::Result<Pat> {
    input.parse::<Expr>()?;
    input.parse::<Token![,]>()?;
    let pat = Pat::parse_multi_with_leading_vert(input)?;
    input.parse::<proc_macro2::TokenStream>()?;
    Ok(pat)
}

/// Adds the variants that `pat` itself stands for, without those of the patterns in its fields.
fn alternatives(pat: &Pat, out: &mut Vec<Variant>) {
    match pat {
        Pat::Or(any) => any.cases.iter().for_each(|case| alternatives(case, out)),
        Pat::Paren(inner) => alternatives(&inner.pat, out),
        Pat::Reference(inner) => alternatives(&inner.pat, out),
        Pat::Ident(bound) => {
            if let Some((_, inner)) = &bound.subpat {
                alternatives(inner, out);
            }
        }
        Pat::TupleStruct(variant) => out.extend(last_two(&variant.path)),
        Pat::Struct(variant) => out.extend(last_two(&variant.path)),
        Pat::Path(variant) => out.extend(last_two(&variant.path)),
        _ => {}
    }
}

/// Whether `pat` takes every value: `_`, or a name that it binds. A name that starts with a capital letter is a constant or
/// an imported variant.
fn takes_all(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) => true,
        Pat::Ident(bound) => bound.subpat.is_none() && !bound.ident.to_string().starts_with(char::is_uppercase),
        Pat::Paren(inner) => takes_all(&inner.pat),
        Pat::Or(any) => any.cases.iter().any(takes_all),
        _ => false,
    }
}

/// Whether `arm`, which matches a value of the enum `of`, calls the function `name` of `owner`, or passes it on as a value.
fn calls(arm: &Arm, name: &Ident, owner: Option<&str>, of: &str, holding: &[Holding]) -> bool {
    let mut calls = Calls { name, owner, of, holding, held: HashMap::new(), found: false };
    calls.bind(&arm.pat, Held::One);
    calls.visit_arm(arm);
    calls.found
}

struct Calls<'a> {
    name: &'a Ident,
    /// The type of a method; `None` for a function outside an `impl`.
    owner: Option<&'a str>,
    /// The enum that the arm matches.
    of: &'a str,
    holding: &'a [Holding],
    /// The names of values of the enum, and of what has such values in it.
    held: HashMap<String, Held>,
    found: bool,
}

impl Calls<'_> {
    /// Notes the names that `pat` gives to values of the enum, when it matches `held`.
    fn bind(&mut self, pat: &Pat, held: Held) {
        match pat {
            Pat::Ident(bound) => {
                self.held.insert(bound.ident.to_string(), held);
                if let Some((_, inner)) = &bound.subpat {
                    self.bind(inner, held);
                }
            }
            Pat::Or(any) => any.cases.iter().for_each(|case| self.bind(case, held)),
            Pat::Paren(inner) => self.bind(&inner.pat, held),
            Pat::Reference(inner) => self.bind(&inner.pat, held),
            Pat::Type(inner) => self.bind(&inner.pat, held),
            // The first of a pair that counts is the position.
            Pat::Tuple(parts) => {
                for (index, part) in parts.elems.iter().enumerate() {
                    if held == Held::Counted && index == 0 {
                        for name in bound_names(part) {
                            self.held.remove(&name.to_string());
                        }
                    } else {
                        self.bind(part, Held::One);
                    }
                }
            }
            Pat::Slice(parts) => parts.elems.iter().for_each(|part| self.bind(part, held.inside())),
            Pat::TupleStruct(variant) => match self.fields(&variant.path) {
                Some(Holding { len, fields, .. }) => {
                    let rest = variant.elems.iter().position(|part| matches!(part, Pat::Rest(_)));
                    for (at, part) in variant.elems.iter().enumerate() {
                        let after = rest.filter(|rest| at > *rest).and_then(|_| (len + at).checked_sub(variant.elems.len()));
                        self.bind_field(part, &after.unwrap_or(at).to_string(), fields);
                    }
                }
                None if variant.path.is_ident("Some") || variant.path.is_ident("Ok") => {
                    variant.elems.iter().for_each(|part| self.bind(part, held.inside()));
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
                        self.bind_field(&field.pat, &name, fields);
                    }
                }
            }
            _ => {}
        }
    }

    fn bind_field(&mut self, pat: &Pat, name: &str, fields: &[(String, Held)]) {
        if let Some((_, held)) = fields.iter().find(|(field, _)| field == name) {
            self.bind(pat, *held);
        }
    }
}

impl<'a> Calls<'a> {
    /// The variant of the enum that a pattern with this path matches, when it holds the enum.
    fn fields(&self, path: &syn::Path) -> Option<&'a Holding> {
        let (of, variant) = last_two(path)?;
        let same = of == self.of || (of == "Self" && self.owner == Some(self.of));
        self.holding.iter().find(|held| same && held.variant == variant)
    }

    /// How `expr` leads to values of the enum, when it starts at a name of [`Self::held`].
    fn held(&self, expr: &Expr) -> Option<Held> {
        match bare(expr) {
            Expr::Path(local) => self.held.get(&local.path.get_ident()?.to_string()).copied(),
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

impl<'ast> Visit<'ast> for Calls<'_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let segments: Vec<&Ident> = e.path.segments.iter().map(|segment| &segment.ident).collect();
        self.found |= match (segments.as_slice(), self.owner) {
            ([name], None) => *name == self.name,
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
            if let (Some(held), Expr::Closure(closure)) = (held, arg) {
                let around = self.held.clone();
                closure.inputs.iter().for_each(|input| self.bind(input, held.inside()));
                self.visit_expr_closure(closure);
                self.held = around;
            } else {
                self.visit_expr(arg);
            }
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(held) = local.init.as_ref().and_then(|init| self.held(&init.expr)) {
            self.bind(&local.pat, held);
        }
        visit::visit_local(self, local);
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        if let Some(held) = self.held(&e.expr) {
            self.bind(&e.pat, held);
        }
        visit::visit_expr_let(self, e);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        if let Some(held) = self.held(&e.expr) {
            e.arms.iter().for_each(|arm| self.bind(&arm.pat, held));
        }
        visit::visit_expr_match(self, e);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        let around = self.held.clone();
        if let Some(held) = self.held(&e.expr) {
            self.bind(&e.pat, held.inside());
        }
        self.visit_block(&e.body);
        self.held = around;
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Calls::visit_expr(self, &arg);
        }
    }
}
