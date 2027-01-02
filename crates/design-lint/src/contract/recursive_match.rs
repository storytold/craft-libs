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
//! method of the same name on anything else is another one. A call whose arguments are all new values, such as
//! `count(&Row::Leaf)`, reads nothing that the variant holds.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Block, Expr, ExprClosure, ExprMatch, FnArg, Ident, ImplItem, Item, Macro, Member, Pat, Signature, Token, TraitItem};

use crate::report::Finding;
use crate::rules::is_test_attr;
use crate::test_lint::{bound_names, evaluated_macro_args, type_path};
use crate::time_bounds::{impl_item_attrs, item_attrs, trait_item_attrs};

use super::Cx;
use super::bindings::{Scopes, Source, matched, visit_evaluated, visit_match, visit_scopes};
use super::double_press::bare;
use super::types::{Definition, Held, Holding, Home, Imports, definition, imported, items_of, segments, through_imports};

/// A recursive function takes a variant that holds the enum by its wildcard arm.
pub const ID: &str = "contract/recursive-match";

/// The path of an enum as a pattern writes it, and a variant.
type Variant = (Vec<String>, String);

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let imports = HashMap::from([(Vec::new(), HashMap::new())]);
    let mut enums = Enums { include_tests: cx.include_tests, module: Some(Vec::new()), found: HashMap::new(), imports };
    enums.visit_file(cx.file);
    let in_test = cx.file.attrs.iter().any(is_test_attr);
    let Enums { found, imports, .. } = enums;
    let mut functions = Functions { cx, out, enums: found, imports, scopes: Vec::new(), owner: None, in_test };
    if !functions.skipped(&cx.file.attrs) {
        functions.in_scope(Some(Vec::new()), cx.file.items.iter(), |walk| walk.visit_file(cx.file));
    }
}

/// The path of a module in the file. `None` for a module in test code or in a block, which the crate's facts leave out.
type ModulePath = Option<Vec<String>>;

/// An enum of the file and its module.
type Defined = (ModulePath, Definition);

/// The number of `use` items of the file that lead from a path to its enum. Items that lead to each other end there.
const MAX_IMPORTS: usize = 16;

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
    /// What each module of the file imports, those outside test code.
    imports: HashMap<Vec<String>, Imports>,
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
        if let Some(inside) = &inside {
            self.imports.entry(inside.clone()).or_default();
        }
        if let (Item::Use(import), Some(module)) = (item, &self.module) {
            self.imports.entry(module.clone()).or_default().extend(imported(import));
        }
        let around = std::mem::replace(&mut self.module, inside);
        visit::visit_item(self, item);
        self.module = around;
    }
}

/// The enums and functions that a module or a block declares, and what its `use` items bring in.
struct Scope {
    /// The path of the module; `None` for a block too.
    module: ModulePath,
    enums: HashMap<String, Definition>,
    functions: HashSet<String>,
    imports: Imports,
}

/// The type or the trait whose functions are read.
struct Owner {
    /// Its path as the `impl` writes it.
    path: Vec<String>,
    /// `None` when the path leads to no type that is known.
    found: Option<Definition>,
}

struct Functions<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// The enums of this file, for a name that no module around the code has.
    enums: HashMap<String, Vec<Defined>>,
    /// What each module of this file imports.
    imports: HashMap<Vec<String>, Imports>,
    /// The modules and blocks around the function being read, the innermost last.
    scopes: Vec<Rc<Scope>>,
    owner: Option<Owner>,
    in_test: bool,
}

impl Functions<'_, '_> {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    fn inside(&mut self, owner: Option<Owner>, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.owner, owner);
        walk(self);
        self.owner = around;
    }

    /// What `items` give to the code in the module at `module`, or in a block.
    fn scope<'i>(&self, module: ModulePath, items: impl Iterator<Item = &'i Item>) -> Rc<Scope> {
        let items: Vec<&Item> = items.filter(|item| !self.skipped(item_attrs(item))).collect();
        let enums = items.iter().copied().filter_map(enum_of).collect();
        let functions = items.iter().filter_map(|item| if let Item::Fn(item) = item { Some(item.sig.ident.to_string()) } else { None }).collect();
        let imports = items.into_iter().filter_map(|item| if let Item::Use(import) = item { Some(imported(import)) } else { None });
        Rc::new(Scope { module, enums, functions, imports: imports.flatten().collect() })
    }

    /// Reads code that sees `items`, those of the module at `module` or of a block, before those around it.
    fn in_scope<'i>(&mut self, module: ModulePath, items: impl Iterator<Item = &'i Item>, walk: impl FnOnce(&mut Self)) {
        self.scopes.push(self.scope(module, items));
        walk(self);
        self.scopes.pop();
    }

    fn place(&self) -> Place<'_, '_> {
        Place { functions: self, scopes: self.scopes.clone() }
    }

    fn function(&mut self, sig: &Signature, block: &Block) {
        for (span, message) in self.matches(sig, block) {
            self.cx.flag_span(self.out, ID, ID, span, message);
        }
    }

    /// The wildcard arms in `block` that pass over a variant, and what is wrong with each.
    fn matches(&self, sig: &Signature, block: &Block) -> Vec<(Span, String)> {
        let mut body = Matches { name: &sig.ident, place: self.place(), locals: Vec::new(), found: Vec::new() };
        for input in &sig.inputs {
            if let FnArg::Typed(input) = input {
                body.enter(&input.pat, Source::Unknown);
            }
        }
        body.visit_block(block);
        let mut named = Named { place: self.place(), found: HashSet::new() };
        if !body.found.is_empty() {
            named.visit_block(block);
        }
        let passed = body.found.iter().filter_map(|found| self.passed_over(&sig.ident, found, &named));
        passed.map(|(wildcard, message)| (wildcard.pat.span(), message)).collect()
    }

    /// The name of the type at `path`, or the one of the type of the `impl` for `Self`.
    fn name_of<'p>(&'p self, path: &'p [String]) -> Option<&'p String> {
        if *path == ["Self"] { self.owner.as_ref()?.path.last() } else { path.last() }
    }

    /// The type that `path` leads to from the module at `at` through the modules and at most `steps` `use` items of this file.
    /// Without the crate's facts, a path from the crate is taken to start in this file.
    fn in_file(&self, at: &[String], path: &[String], steps: usize) -> Option<&Definition> {
        let (name, modules) = path.split_last()?;
        let mut at = at.to_vec();
        for (place, module) in modules.iter().enumerate() {
            match module.as_str() {
                "self" => {}
                "super" => drop(at.pop()?),
                "crate" => at.clear(),
                _ => {
                    let import = self.imports.get(&at).and_then(|imports| imports.get(module));
                    let child = [at.as_slice(), std::slice::from_ref(module)].concat();
                    if let Some(import) = import.filter(|_| !self.imports.contains_key(&child)) {
                        return self.in_file(&at, &[import.as_slice(), &path[place + 1..]].concat(), steps.checked_sub(1)?);
                    }
                    at = child;
                }
            }
        }
        let import = self.imports.get(&at).and_then(|imports| imports.get(name));
        let around = Some(at);
        // Of two enums that are each for another system, `Place::type_named` takes the last one too.
        let declared = || self.enums.get(name)?.iter().rfind(|(module, _)| *module == around).map(|(_, found)| found);
        let found = self.known(&around, name).or_else(declared);
        found.or_else(|| self.in_file(around.as_deref()?, import?, steps.checked_sub(1)?))
    }

    /// What the crate's facts say about the type `name` of the module at `module`.
    fn known(&self, module: &ModulePath, name: &str) -> Option<&Definition> {
        self.cx.types.definition(module.as_deref()?, name)
    }

    /// The wildcard arm of `found` and what is wrong with it, when the function `name` calls itself in another arm.
    fn passed_over<'m>(&self, name: &Ident, found: &Found<'_, '_, 'm>, named: &Named) -> Option<(&'m Arm, String)> {
        let (arms, place) = (&found.of.arms, &found.place);
        let wildcard = arms.iter().find(|arm| arm.guard.is_none() && takes_all(&arm.pat))?;
        for arm in arms {
            let mut variants = Vec::new();
            alternatives(&arm.pat, &mut variants);
            for (path, variant) in variants.into_iter().filter_map(variant_of) {
                let Some((definition, of)) = place.type_at(&path).zip(self.name_of(&path)) else { continue };
                let holding = &definition.holding;
                if !holding.iter().any(|held| held.variant == variant) {
                    continue;
                }
                let passed = holding.iter().map(|held| &held.variant).filter(|held| !named.has(definition, of, held));
                let missing: Vec<String> = passed.map(|held| format!("`{of}::{held}`")).collect();
                if missing.is_empty() {
                    continue;
                }
                let held = if found.hidden { vec![(name.to_string(), None)] } else { Vec::new() };
                let in_impl = self.owner.as_ref().and_then(|owner| owner.found.as_ref()).is_some_and(|owner| owner.home == definition.home);
                let calls = Calls { name, place: place.clone(), of: definition, in_impl, held, found: false };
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

/// The code being read: the modules and the blocks around it, in which its names are looked up.
#[derive(Clone)]
struct Place<'a, 'c> {
    functions: &'a Functions<'a, 'c>,
    /// The innermost last.
    scopes: Vec<Rc<Scope>>,
}

impl Place<'_, '_> {
    fn open(&mut self, block: &Block) {
        self.scopes.push(self.functions.scope(None, items_of(block)));
    }

    fn close(&mut self) {
        self.scopes.pop();
    }

    /// `path` with the `use` items followed that bring in its first name. Blocks are searched up to the module around them. A
    /// path that the crate's facts have stays as it is, and an enum hides an import further out. [`Functions::in_file`] follows
    /// a path of several names through the imports of the module.
    fn spelled_out(&self, path: &[String]) -> Vec<String> {
        let mut path = path.to_vec();
        for scope in self.scopes.iter().rev() {
            let Scope { module, enums, imports, .. } = &**scope;
            let stays = |path: &[String]| match path {
                [only] => enums.contains_key(only) || self.functions.known(module, only).is_some(),
                _ => module.is_some(),
            };
            path = through_imports(imports, path, &stays);
            if module.is_some() || stays(&path) {
                break;
            }
        }
        path
    }

    /// The type that `path` names from the code being read. Of a path in test code, only the last name is looked up.
    fn type_at(&self, path: &[String]) -> Option<&Definition> {
        let functions = self.functions;
        if *path == ["Self"] {
            return functions.owner.as_ref()?.found.as_ref();
        }
        let path = self.spelled_out(path);
        let (name, modules) = path.split_last()?;
        if modules.is_empty() || functions.in_test {
            return self.type_named(name);
        }
        let around = self.scopes.iter().rev().find_map(|scope| scope.module.as_ref())?;
        functions.cx.types.definition(around, &path.join("::")).or_else(|| functions.in_file(around, &path, MAX_IMPORTS))
    }

    /// The type `name` of the nearest module or block around the code being read, or the one enum of that name in the file.
    fn type_named(&self, name: &str) -> Option<&Definition> {
        let functions = self.functions;
        let mut around = self.scopes.iter().rev();
        let nearest = around.find_map(|scope| functions.known(&scope.module, name).or_else(|| scope.enums.get(name)));
        nearest.or_else(|| match functions.enums.get(name)?.as_slice() {
            [(module, only)] => functions.known(module, name).or(Some(only)),
            _ => None,
        })
    }

    /// Whether `path` leads to the module around the code being read. `crate` is known in the root file of a library or a
    /// program alone, and in test code only `self` is.
    fn is_own_module(&self, path: &[String]) -> bool {
        let functions = self.functions;
        let here = self.scopes.iter().rev().find_map(|scope| scope.module.as_ref()).filter(|_| !functions.in_test);
        let Some(here) = here else { return *path == ["self"] };
        let mut at = here.clone();
        for name in path {
            match name.as_str() {
                "self" => {}
                "super" if !at.is_empty() => drop(at.pop()),
                "crate" if ["src/lib.rs", "src/main.rs"].iter().any(|root| functions.cx.path.ends_with(root)) => at.clear(),
                "super" | "crate" => return false,
                _ => at.push(name.clone()),
            }
        }
        at == *here
    }

    /// Whether a block in the function `name` declares another function of that name or imports one.
    fn hides_function(&self, name: &str) -> bool {
        let mut inside = self.scopes.iter().skip(self.functions.scopes.len()).rev();
        let hides = inside.find_map(|scope| {
            let imported = scope.imports.get(name).and_then(|path| path.split_last());
            let other = imported.map(|(last, of)| last != name || !self.is_own_module(of));
            other.or_else(|| scope.functions.contains(name).then_some(true))
        });
        hides.unwrap_or(false)
    }

    /// Whether `path` leads to the type of the `impl`.
    fn is_owner(&self, path: &[String]) -> bool {
        let Some(owner) = &self.functions.owner else { return false };
        let same = |found: &Definition| owner.found.as_ref().is_some_and(|owner| owner.home == found.home);
        *path == ["Self"] || self.type_at(path).map_or_else(|| path == owner.path.as_slice(), same)
    }
}

impl<'ast> Visit<'ast> for Functions<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let test = item_attrs(item).iter().any(is_test_attr);
        if test && !self.cx.include_tests {
            return;
        }
        let path = match item {
            Item::Impl(block) => type_path(&block.self_ty),
            Item::Trait(item) => Some(vec![item.ident.to_string()]),
            _ => None,
        };
        let around = self.in_test;
        self.in_test |= test;
        let owner = path.map(|path| Owner { found: self.place().type_at(&path).cloned(), path });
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

/// A `match` of a function.
struct Found<'a, 'c, 'ast> {
    of: &'ast ExprMatch,
    place: Place<'a, 'c>,
    /// A local around the `match` has the name of the function.
    hidden: bool,
}

/// Finds every `match` of the function `name`, without those of the functions inside it.
struct Matches<'a, 'c, 'ast> {
    name: &'a Ident,
    place: Place<'a, 'c>,
    /// Whether each parameter and local around the code being read has the name of the function.
    locals: Vec<bool>,
    found: Vec<Found<'a, 'c, 'ast>>,
}

impl Scopes for Matches<'_, '_, '_> {
    fn open_block(&mut self, block: &Block) {
        self.place.open(block);
    }

    fn close_block(&mut self) {
        self.place.close();
    }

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

impl<'ast> Visit<'ast> for Matches<'_, '_, 'ast> {
    visit_scopes!('ast);

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.found.push(Found { of: e, place: self.place.clone(), hidden: self.locals.contains(&true) });
        visit_match(self, e);
    }
}

/// The variants that the patterns of a function name, also in `if let` and `matches!`.
struct Named<'a, 'c> {
    place: Place<'a, 'c>,
    /// Where the enum of each is declared, when it is known, and the names of the enum and the variant.
    found: HashSet<(Option<Home>, String, String)>,
}

impl Named<'_, '_> {
    /// Whether the variant `variant` of the enum `name`, whose definition is `of`, is named. An enum that is not known counts
    /// by its name.
    fn has(&self, of: &Definition, name: &str, variant: &str) -> bool {
        let same = |home: &Option<Home>, other: &str| home.as_ref().map_or(other == name, |home| *home == of.home);
        self.found.iter().any(|(home, other, named)| named == variant && same(home, other))
    }
}

impl<'ast> Visit<'ast> for Named<'_, '_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.place.open(block);
        visit::visit_block(self, block);
        self.place.close();
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        let mut variants = Vec::new();
        alternatives(pat, &mut variants);
        for (path, variant) in variants.into_iter().filter_map(variant_of) {
            if let Some(name) = self.place.functions.name_of(&path) {
                let home = self.place.type_at(&path).map(|found| found.home.clone());
                self.found.insert((home, name.clone(), variant));
            }
        }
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
    place: Place<'a, 'c>,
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
        let same = self.place.type_at(&of)?.home == self.of.home;
        self.of.holding.iter().find(|held| same && held.variant == variant)
    }

    /// How `expr` leads to values of the enum, when it starts at a name of [`Self::held`].
    fn held(&self, expr: &Expr) -> Option<Held> {
        match bare(expr) {
            Expr::Path(local) => self.local(local.path.get_ident()?)?.1.clone(),
            Expr::Index(at) => at_index(&self.held(&at.expr)?, &at.index),
            Expr::Field(field) => match (self.held(&field.base)?, &field.member) {
                (Held::Tuple(fields), Member::Unnamed(at)) => fields.get(usize::try_from(at.index).ok()?)?.clone(),
                _ => None,
            },
            Expr::Try(inner) => self.held(&inner.expr)?.item(),
            Expr::MethodCall(call) => {
                let held = self.held(&call.receiver)?;
                match call.method.to_string().as_str() {
                    "as_ref" | "as_mut" | "as_deref" | "as_deref_mut" | "borrow" | "clone" => Some(held),
                    "enumerate" => held.item().map(|item| Held::each(Held::Tuple(vec![None, Some(item)]))),
                    "get" => at_index(&held, call.args.first()?).map(Held::each),
                    "iter" | "iter_mut" | "into_iter" | "rev" | "skip" | "take" | "filter" | "first" | "last" | "next" | "as_slice" | "to_vec"
                    | "ok" => held.item().map(Held::each),
                    "keys" | "into_keys" | "values" | "values_mut" | "into_values" => {
                        let Held::Map(key, value) = held else { return None };
                        let side = if call.method.to_string().ends_with("keys") { key } else { value };
                        side.map(Held::Each)
                    }
                    "err" => held.error().map(Held::each),
                    "unwrap" | "expect" => held.item(),
                    "unwrap_err" | "expect_err" => held.error(),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether `expr` makes a value from literals, constants and constructors alone, so that nothing of the matched value is in
    /// it. What another function gives is not known.
    fn is_new(&self, expr: &Expr) -> bool {
        match bare(expr) {
            Expr::Lit(_) => true,
            Expr::Path(path) => self.is_constant(&path.path),
            Expr::Call(call) => self.is_constructor(&call.func) && call.args.iter().all(|arg| self.is_new(arg)),
            Expr::Struct(made) => made.fields.iter().map(|field| &field.expr).chain(made.rest.as_deref()).all(|expr| self.is_new(expr)),
            Expr::Tuple(parts) => parts.elems.iter().all(|part| self.is_new(part)),
            Expr::Array(list) => list.elems.iter().all(|item| self.is_new(item)),
            Expr::Repeat(list) => self.is_new(&list.expr),
            Expr::Unary(inner) => self.is_new(&inner.expr),
            Expr::Macro(mac) => mac.mac.path.is_ident("vec") && evaluated_macro_args(&mac.mac).iter().all(|arg| self.is_new(arg)),
            _ => false,
        }
    }

    /// Whether a method of `self` that gets `args` reads a new value of the enum and nothing else that the code shows. `self`
    /// can hold the matched value too, so new values of other types alone do not tell.
    fn on_new_row(&self, args: &Punctuated<Expr, Token![,]>) -> bool {
        let is_row = |arg: &Expr| {
            let path = match bare(arg) {
                Expr::Path(variant) => &variant.path,
                Expr::Struct(variant) => &variant.path,
                Expr::Call(call) => match bare(&call.func) {
                    Expr::Path(variant) => &variant.path,
                    _ => return false,
                },
                _ => return false,
            };
            variant_of(path).and_then(|(of, _)| self.place.type_at(&of)).is_some_and(|found| found.home == self.of.home)
        };
        args.iter().all(|arg| self.is_new(arg)) && args.iter().any(is_row)
    }

    /// Whether `path` names a constant, a variant or a struct. Their names start with a capital letter.
    fn is_constant(&self, path: &syn::Path) -> bool {
        path.segments.last().is_some_and(|last| last.ident.to_string().starts_with(char::is_uppercase))
            && path.get_ident().is_none_or(|name| self.local(name).is_none())
    }

    /// Whether `function` is a tuple variant or struct, or the `new` of a pointer to one value.
    fn is_constructor(&self, function: &Expr) -> bool {
        let Expr::Path(function) = bare(function) else { return false };
        let names = segments(&function.path);
        self.is_constant(&function.path)
            || matches!(names.as_slice(), [.., pointer, new] if new == "new" && matches!(pointer.as_str(), "Box" | "Rc" | "Arc"))
    }
}

impl Scopes for Calls<'_, '_> {
    fn open_block(&mut self, block: &Block) {
        self.place.open(block);
    }

    fn close_block(&mut self) {
        self.place.close();
    }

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
            Some((name, of)) if *self.name == *name => match (of, &self.place.functions.owner) {
                ([], None) => self.local(self.name).is_none() && !self.place.hides_function(name),
                ([_, ..], None) => self.place.is_own_module(of),
                ([_, ..], Some(_)) => self.place.is_owner(of),
                _ => false,
            },
            _ => false,
        };
        visit::visit_expr_path(self, e);
    }

    // A call that gets new values alone reads nothing that the variant holds. The function still counts as an argument.
    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        let on_new = !e.args.is_empty() && e.args.iter().all(|arg| self.is_new(arg));
        if !(on_new && matches!(bare(&e.func), Expr::Path(_))) {
            self.visit_expr(&e.func);
        }
        e.args.iter().for_each(|arg| self.visit_expr(arg));
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        let held = self.held(&e.receiver);
        if e.method == *self.name {
            let on_self = matches!(bare(&e.receiver), Expr::Path(receiver) if receiver.path.is_ident("self"));
            let on_self = on_self && self.place.functions.owner.is_some() && !self.on_new_row(&e.args);
            self.found |= on_self || self.in_impl && held == Some(Held::One);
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
