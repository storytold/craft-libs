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
//! looked up in the module around the function and in the modules around that one. Where none of them has it, it is the one
//! enum of that name in the file, and a name that several enums of the file have is not known. A path such as
//! `rows::Row::Group` leads to the enum of that module alone. In test code only its last two names count.
//!
//! A variant of another enum of the same name does not count as named. A pattern whose enum is not known counts by the name.
//!
//! A local that has the name of the function hides the function.
//!
//! A method calls itself when it is called on `self`, or, in an `impl` of the enum, on a value that the variant holds. A
//! method of the same name on anything else is another one.

use std::collections::{HashMap, HashSet};

use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Block, Expr, ExprClosure, ExprMatch, FnArg, Ident, ImplItem, Item, Macro, Member, Pat, Signature, Token, TraitItem};

use crate::report::Finding;
use crate::rules::is_test_attr;
use crate::test_lint::{bound_names, type_path};
use crate::time_bounds::{impl_item_attrs, item_attrs, trait_item_attrs};

use super::Cx;
use super::bindings::{Scopes, Source, matched, visit_evaluated, visit_match, visit_scopes};
use super::double_press::bare;
use super::types::{Definition, Held, Holding, Home, definition, imported, segments};

/// A recursive function takes a variant that holds the enum by its wildcard arm.
pub const ID: &str = "contract/recursive-match";

/// The path of an enum as a pattern writes it, and a variant.
type Variant = (Vec<String>, String);

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let mut enums = Enums { include_tests: cx.include_tests, module: Some(Vec::new()), found: HashMap::new() };
    enums.visit_file(cx.file);
    let in_test = cx.file.attrs.iter().any(is_test_attr);
    let mut functions = Functions { cx, out, enums: enums.found, scopes: Vec::new(), owner: None, in_test };
    if !functions.skipped(&cx.file.attrs) {
        functions.in_scope(Some(Vec::new()), cx.file.items.iter(), |walk| walk.visit_file(cx.file));
    }
}

/// The path of a module in the file. `None` for a module in test code or in a block, which the crate's facts leave out.
type ModulePath = Option<Vec<String>>;

/// An enum of the file and its module.
type Defined = (ModulePath, Definition);

/// The name and the definition of an enum.
fn enum_of(item: &Item) -> Option<(String, Definition)> {
    let Item::Enum(declared) = item else { return None };
    let (name, facts) = definition(item)?;
    let start = declared.ident.span().start();
    Some((name, Definition { home: Home::File(start.line, start.column), holding: facts.holding }))
}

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
        if let Some((name, found)) = enum_of(item) {
            self.found.entry(name).or_default().push((self.module.clone(), found));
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

/// The enums that a module or a block declares, and what its `use` items bring in.
struct Scope {
    /// The path of the module; `None` for a block too.
    module: ModulePath,
    enums: HashMap<String, Definition>,
    imports: HashMap<String, Vec<String>>,
}

struct Functions<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// The enums of this file, for a name that no module around the code has.
    enums: HashMap<String, Vec<Defined>>,
    /// The modules and blocks around the code being read, the innermost last.
    scopes: Vec<Scope>,
    /// The path of the type or the trait whose functions are read, as the `impl` writes it.
    owner: Option<Vec<String>>,
    in_test: bool,
}

impl Functions<'_, '_> {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    fn inside(&mut self, owner: Option<Vec<String>>, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.owner, owner);
        walk(self);
        self.owner = around;
    }

    /// Reads code that sees the enums among `items`, those of the module at `module` or of a block, before those around it.
    fn in_scope<'i>(&mut self, module: ModulePath, items: impl Iterator<Item = &'i Item>, walk: impl FnOnce(&mut Self)) {
        let items: Vec<&Item> = items.filter(|item| !self.skipped(item_attrs(item))).collect();
        let enums = items.iter().copied().filter_map(enum_of).collect();
        let imports =
            items.into_iter().filter_map(|item| if let Item::Use(import) = item { Some(imported(import)) } else { None }).flatten().collect();
        self.scopes.push(Scope { module, enums, imports });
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
        for found in body.found {
            if let Some((wildcard, message)) = self.passed_over(&sig.ident, &found, &named) {
                self.cx.flag_span(self.out, ID, ID, wildcard.pat.span(), message);
            }
        }
    }

    /// `path`, or the type of the `impl` for `Self`.
    fn written<'p>(&'p self, path: &'p [String]) -> Option<&'p [String]> {
        if *path == ["Self"] { self.owner.as_deref() } else { Some(path) }
    }

    /// `path` with the path of the `use` item in front that brings in its first name. Blocks are searched up to the module
    /// around them. A path that the crate's facts have stays as it is, and an enum hides an import further out.
    fn spelled_out(&self, path: &[String]) -> Vec<String> {
        for Scope { module, enums, imports } in self.scopes.iter().rev() {
            let known = module.as_ref().is_some_and(|module| self.cx.types.definition(module, &path.join("::")).is_some());
            if known || matches!(path, [only] if enums.contains_key(only)) {
                break;
            }
            if let Some((import, rest)) = path.split_first().and_then(|(first, rest)| Some((imports.get(first)?, rest))) {
                return [import.as_slice(), rest].concat();
            }
            if module.is_some() {
                break;
            }
        }
        path.to_vec()
    }

    /// The type that `path` names from the code being read. Of a path in test code, only the last name is looked up.
    fn type_at(&self, path: &[String]) -> Option<&Definition> {
        let path = self.spelled_out(self.written(path)?);
        let (name, modules) = path.split_last()?;
        if modules.is_empty() || self.in_test { self.type_named(name) } else { self.type_in(modules, name) }
    }

    /// Whether both paths lead to one type that is known.
    fn same_type(&self, a: &[String], b: &[String]) -> bool {
        self.type_at(a).zip(self.type_at(b)).is_some_and(|(a, b)| a.home == b.home)
    }

    /// The type `name` in the module that the path `modules` leads to from the code being read. Without the crate's facts, a
    /// path from the crate is taken to start in this file.
    fn type_in(&self, modules: &[String], name: &str) -> Option<&Definition> {
        let around = self.scopes.iter().rev().find_map(|scope| scope.module.as_ref())?;
        if let Some(found) = self.cx.types.definition(around, &format!("{}::{name}", modules.join("::"))) {
            return Some(found);
        }
        let mut at = around.clone();
        for module in modules {
            match module.as_str() {
                "self" => {}
                "super" => drop(at.pop()?),
                "crate" => at.clear(),
                _ => at.push(module.clone()),
            }
        }
        let at = Some(at);
        // Of two enums that are each for another system, `type_named` takes the last one too.
        let declared = || self.enums.get(name)?.iter().rfind(|(module, _)| *module == at).map(|(_, found)| found);
        self.known(&at, name).or_else(declared)
    }

    /// The type `name` of the nearest module or block around the code being read, or the one enum of that name in the file.
    fn type_named(&self, name: &str) -> Option<&Definition> {
        let mut around = self.scopes.iter().rev();
        let nearest = around.find_map(|scope| self.known(&scope.module, name).or_else(|| scope.enums.get(name)));
        nearest.or_else(|| match self.enums.get(name)?.as_slice() {
            [(module, only)] => self.known(module, name).or(Some(only)),
            _ => None,
        })
    }

    /// What the crate's facts say about the type `name` of the module at `module`.
    fn known(&self, module: &ModulePath, name: &str) -> Option<&Definition> {
        self.cx.types.definition(module.as_deref()?, name)
    }

    /// Whether `named` has the variant `variant` of the enum at `of`, whose definition is `found`. An enum that is not known
    /// counts by its name.
    fn is_named(&self, named: &Named, of: &[String], found: &Definition, variant: &str) -> bool {
        let same_name = |path: &[String]| self.written(path).and_then(<[String]>::last) == self.written(of).and_then(<[String]>::last);
        let same = |path: &[String]| self.type_at(path).map_or_else(|| same_name(path), |other| other.home == found.home);
        named.0.iter().any(|(path, name)| name == variant && same(path))
    }

    /// The wildcard arm of `found` and what is wrong with it, when the function `name` calls itself in another arm.
    fn passed_over<'m>(&self, name: &Ident, found: &Found<'m>, named: &Named) -> Option<(&'m Arm, String)> {
        let arms = &found.of.arms;
        let wildcard = arms.iter().find(|arm| arm.guard.is_none() && takes_all(&arm.pat))?;
        for arm in arms {
            let mut variants = Vec::new();
            alternatives(&arm.pat, &mut variants);
            for (path, variant) in variants.into_iter().filter_map(variant_of) {
                let Some((definition, of)) = self.type_at(&path).zip(self.written(&path).and_then(<[String]>::last)) else { continue };
                let holding = &definition.holding;
                if !holding.iter().any(|held| held.variant == variant) {
                    continue;
                }
                let passed = holding.iter().map(|held| &held.variant).filter(|held| !self.is_named(named, &path, definition, held));
                let missing: Vec<String> = passed.map(|held| format!("`{of}::{held}`")).collect();
                if missing.is_empty() {
                    continue;
                }
                let held = if found.hidden { vec![(name.to_string(), None)] } else { Vec::new() };
                let in_impl = self.same_type(&["Self".to_owned()], &path);
                let calls = Calls { name, functions: self, of: definition, in_impl, held, found: false };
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
            Item::Impl(block) => type_path(&block.self_ty),
            Item::Trait(item) => Some(vec![item.ident.to_string()]),
            _ => None,
        };
        let around = self.in_test;
        self.in_test |= test;
        self.inside(owner, |walk| visit::visit_item(walk, item));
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
        self.0.extend(variants.into_iter().filter_map(variant_of));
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

/// The enum and the variant of a path such as `rows::Row::Group`.
fn variant_of(path: &syn::Path) -> Option<Variant> {
    let mut of = segments(path);
    let variant = of.pop()?;
    (!of.is_empty()).then_some((of, variant))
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

/// What the method `method`, called on `held`, gives to the parameter at `parameter` of a closure that is its argument at
/// `argument`. The first parameter of a fold is the result so far, and the one of a scan is its state.
fn given(held: &Held, method: &Ident, argument: usize, parameter: usize) -> Option<Held> {
    // A map gives the key and the value one by one.
    if let Held::Map(key, value) = held
        && (method == "retain" || method == "extract_if")
    {
        let side = if parameter == 0 { key } else { value };
        return side.as_deref().cloned();
    }
    match (method.to_string().as_str(), argument, parameter) {
        ("fold" | "rfold" | "try_fold" | "try_rfold" | "scan", _, 0) => None,
        ("map_err" | "or_else" | "unwrap_or_else" | "is_err_and" | "inspect_err", ..) | ("map_or_else", 0, _) => held.error(),
        _ => held.item(),
    }
}

/// What `held` has at `index`, which can be a range.
fn at_index(held: &Held, index: &Expr) -> Option<Held> {
    if matches!(bare(index), Expr::Range(_)) { Some(held.clone()) } else { held.element() }
}

/// The patterns of a tuple of `len` fields, each with the position of its field. Those behind `..` count from the end.
fn at_fields(parts: &Punctuated<Pat, Token![,]>, len: usize) -> impl Iterator<Item = (usize, &Pat)> {
    let rest = parts.iter().position(|part| matches!(part, Pat::Rest(_)));
    parts.iter().enumerate().filter_map(move |(at, part)| {
        let behind = rest.is_some_and(|rest| at > rest);
        Some((if behind { (len + at).checked_sub(parts.len())? } else { at }, part))
    })
}

/// Looks for a call of the function `name` in an arm.
struct Calls<'a, 'c> {
    name: &'a Ident,
    /// The functions around the arm, which know the types that its paths name.
    functions: &'a Functions<'a, 'c>,
    /// The enum that the arm matches.
    of: &'a Definition,
    /// The function is in an `impl` of that enum.
    in_impl: bool,
    /// The names that are bound around the code being read, the innermost last, and how each leads to values of the enum.
    /// `None` for a name of something else.
    held: Vec<(String, Option<Held>)>,
    found: bool,
}

impl Calls<'_, '_> {
    /// Whether `arm`, which matches a value of the enum, calls the function or passes it on as a value.
    fn in_arm(mut self, arm: &Arm) -> bool {
        self.bind(&arm.pat, Some(&Held::One));
        self.visit_arm(arm);
        self.found
    }

    /// Adds the names of `pat`, which matches `held`. Each one hides an earlier name, also when what it holds is not known.
    fn bind(&mut self, pat: &Pat, held: Option<&Held>) {
        self.held.extend(bound_names(pat).into_iter().map(|name| (name.to_string(), None)));
        if let Some(held) = held {
            self.note(pat, held);
        }
    }

    /// Notes the names that `pat` gives to values of the enum, when it matches `held`.
    fn note(&mut self, pat: &Pat, held: &Held) {
        match pat {
            Pat::Ident(bound) => {
                self.held.push((bound.ident.to_string(), Some(held.clone())));
                if let Some((_, inner)) = &bound.subpat {
                    self.note(inner, held);
                }
            }
            Pat::Or(any) => any.cases.iter().for_each(|case| self.note(case, held)),
            Pat::Paren(inner) => self.note(&inner.pat, held),
            Pat::Reference(inner) => self.note(&inner.pat, held),
            Pat::Type(inner) => self.note(&inner.pat, held),
            Pat::Tuple(parts) => {
                if let Held::Tuple(fields) = held {
                    at_fields(&parts.elems, fields.len()).for_each(|(at, part)| self.note_some(part, fields.get(at).and_then(Option::as_ref)));
                }
            }
            Pat::Slice(parts) => {
                let item = held.item();
                // `rest @ ..` is a list too.
                let is_list =
                    |part: &Pat| matches!(part, Pat::Ident(bound) if matches!(&bound.subpat, Some((_, rest)) if matches!(**rest, Pat::Rest(_))));
                parts.elems.iter().for_each(|part| self.note_some(part, if is_list(part) { Some(held) } else { item.as_ref() }));
            }
            Pat::TupleStruct(variant) => match self.fields(&variant.path) {
                Some(Holding { len, fields, .. }) => {
                    at_fields(&variant.elems, *len).for_each(|(at, part)| self.note_field(part, &at.to_string(), fields));
                }
                None => {
                    let inner = if variant.path.is_ident("Some") || variant.path.is_ident("Ok") {
                        held.item()
                    } else if variant.path.is_ident("Err") {
                        held.error()
                    } else {
                        None
                    };
                    variant.elems.iter().for_each(|part| self.note_some(part, inner.as_ref()));
                }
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
        self.note_some(pat, fields.iter().find(|(field, _)| field == name).map(|(_, held)| held));
    }

    fn note_some(&mut self, pat: &Pat, held: Option<&Held>) {
        if let Some(held) = held {
            self.note(pat, held);
        }
    }

    /// The entry of [`Self::held`] that `name` stands for; `None` when no local has the name.
    fn local(&self, name: &Ident) -> Option<&(String, Option<Held>)> {
        self.held.iter().rev().find(|(local, _)| name == local)
    }
}

impl<'a> Calls<'a, '_> {
    /// Reads a closure that the method `method`, called on `receiver`, takes as its argument at `argument`.
    fn callback(&mut self, receiver: Option<&Held>, method: &Ident, argument: usize, closure: &ExprClosure) {
        let around = self.held.len();
        for (at, input) in closure.inputs.iter().enumerate() {
            let held = receiver.and_then(|receiver| given(receiver, method, argument, at));
            self.bind(input, held.as_ref());
        }
        visit::visit_expr_closure(self, closure);
        self.held.truncate(around);
    }

    /// The variant of the enum that a pattern with this path matches, when it holds the enum.
    fn fields(&self, path: &syn::Path) -> Option<&'a Holding> {
        let (of, variant) = variant_of(path)?;
        let same = self.functions.type_at(&of)?.home == self.of.home;
        self.of.holding.iter().find(|held| same && held.variant == variant)
    }

    /// How `expr` leads to values of the enum, when it starts at a name of [`Self::held`].
    fn held(&self, expr: &Expr) -> Option<Held> {
        match bare(expr) {
            Expr::Path(local) => self.local(local.path.get_ident()?)?.1.clone(),
            Expr::Index(at) => at_index(&self.held(&at.expr)?, &at.index),
            Expr::Try(inner) => self.held(&inner.expr)?.item(),
            Expr::MethodCall(call) => {
                let held = self.held(&call.receiver)?;
                match call.method.to_string().as_str() {
                    "as_ref" | "as_mut" | "as_deref" | "as_deref_mut" | "borrow" | "clone" => Some(held),
                    "enumerate" => held.item().map(|item| Held::each(Held::Tuple(vec![None, Some(item)]))),
                    "get" => at_index(&held, call.args.first()?).map(Held::each),
                    "iter" | "iter_mut" | "into_iter" | "rev" | "skip" | "take" | "filter" | "first" | "last" | "next" | "as_slice" | "to_vec"
                    | "ok" => held.item().map(Held::each),
                    "err" => held.error().map(Held::each),
                    "unwrap" | "expect" => held.item(),
                    "unwrap_err" | "expect_err" => held.error(),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

impl Scopes for Calls<'_, '_> {
    fn bound(&self) -> usize {
        self.held.len()
    }

    fn release(&mut self, len: usize) {
        self.held.truncate(len);
    }

    fn enter(&mut self, pat: &Pat, source: Source<'_>) {
        let held = match source {
            Source::Value(value) => self.held(value),
            Source::Item(items) => self.held(items).and_then(|items| items.item()),
            Source::Unknown => None,
        };
        self.bind(pat, held.as_ref());
    }
}

impl<'ast> Visit<'ast> for Calls<'_, '_> {
    visit_scopes!('ast);

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let path = segments(&e.path);
        self.found |= match path.split_last() {
            Some((name, of)) if *self.name == *name => match (of, &self.functions.owner) {
                ([], None) => self.local(self.name).is_none(),
                ([module], None) => module == "self",
                ([_, ..], Some(owner)) => {
                    *of == ["Self"] || self.functions.type_at(of).map_or(of == owner.as_slice(), |_| self.functions.same_type(of, owner))
                }
                _ => false,
            },
            _ => false,
        };
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        let held = self.held(&e.receiver);
        if e.method == *self.name {
            let on_self = matches!(bare(&e.receiver), Expr::Path(receiver) if receiver.path.is_ident("self"));
            self.found |= self.functions.owner.is_some() && on_self || self.in_impl && held == Some(Held::One);
        }
        self.visit_expr(&e.receiver);
        if let Some(args) = &e.turbofish {
            self.visit_angle_bracketed_generic_arguments(args);
        }
        for (at, arg) in e.args.iter().enumerate() {
            if let Expr::Closure(closure) = arg {
                self.callback(held.as_ref(), &e.method, at, closure);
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
