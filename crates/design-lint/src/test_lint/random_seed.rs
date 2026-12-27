//! `test/random-seed`: test code that draws other input on every run, or that `PROPTEST_RNG_SEED` cannot reach.

use std::collections::HashMap;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::visit::{self, Visit};
use syn::{Attribute, ImplItem, Item, ItemUse, TraitItem, UseTree};

use super::{RANDOM_SEED, finding, imports, is_test_code};
use crate::report::Finding;
use crate::time_bounds::FunctionLines;

/// The variable that sets the seed of every property test.
const SEED_VARIABLE: &str = "PROPTEST_RNG_SEED";

/// The names in `rand` and its parts for a generator that the system seeds, whatever path they come by.
const UNSEEDED: [&str; 6] = ["thread_rng", "from_entropy", "from_os_rng", "try_from_os_rng", "OsRng", "SysRng"];

/// The functions of `rand` that use the thread's generator or make one that the system seeds. Other code has functions
/// of these names, so they count by the path `rand::` or an import from it.
const OF_RAND: [&str; 8] = ["rng", "make_rng", "random", "random_iter", "random_range", "random_bool", "random_ratio", "fill"];

/// The type that runs a property test without `proptest!`.
const RUNNER: &str = "TestRunner";

/// The findings of one file, and the lines of each property in a `proptest!` of its test code, which a marker above the
/// property covers. `test_file` makes the whole file test code.
pub(super) fn check(src: &str, tree: &syn::File, test_file: bool) -> (Vec<Finding>, Vec<FunctionLines>) {
    if !["rand::", RUNNER].iter().chain(&UNSEEDED).any(|word| src.contains(word)) {
        return (Vec::new(), Vec::new());
    }
    let modules = vec![Imported::of_module(&[], &tree.items)];
    let mut finder = Finder { modules, test: test_file, findings: Vec::new(), properties: Vec::new() };
    finder.visit_file(tree);
    (finder.findings, finder.properties)
}

/// How many `super::` an import starts with.
fn supers(tree: &UseTree) -> usize {
    match tree {
        UseTree::Path(path) if path.ident == "super" => 1 + supers(&path.tree),
        _ => 0,
    }
}

/// The imports of a module itself, without those in its functions and modules.
fn uses_of(items: &[Item]) -> Vec<&ItemUse> {
    items.iter().filter_map(|item| if let Item::Use(item) = item { Some(item) } else { None }).collect()
}

/// The imports inside one function or other item.
#[derive(Default)]
struct Uses<'ast>(Vec<&'ast ItemUse>);

impl<'ast> Visit<'ast> for Uses<'ast> {
    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        self.0.push(item);
    }
}

/// The names that imports give the functions [`OF_RAND`], the generators [`UNSEEDED`] and [`RUNNER`], each with the name
/// it has in its crate.
#[derive(Clone, Default)]
struct Imported(HashMap<String, String>);

impl Imported {
    /// The names in a function of the last of `modules`, with the imports `uses` inside it. An import in one of its blocks
    /// says nothing about the other blocks, so none takes a name out.
    fn in_function(modules: &[Self], uses: &[&ItemUse]) -> Self {
        let Some((module, around)) = modules.split_last() else {
            return Self::default();
        };
        let mut own = Self::default();
        own.add(uses, around);
        let mut names = module.clone();
        names.0.extend(own.0);
        names
    }

    /// The names in a module inside the last of `around`, which sees only what it imports itself.
    fn of_module(around: &[Self], items: &[Item]) -> Self {
        let mut names = Self::default();
        names.add(&uses_of(items), around);
        names.hide(items);
        names
    }

    /// Adds imports. `around` holds the names of the modules around, the nearest one last.
    fn add(&mut self, uses: &[&ItemUse], around: &[Self]) {
        let found = uses.iter().flat_map(|item| {
            // `super::super::` means the module around the nearest one.
            let outer = around.len().checked_sub(supers(&item.tree).max(1)).map(|at| &around[at]);
            imports(&item.tree, "").into_iter().map(move |import| (import, outer))
        });
        let (globs, named): (Vec<_>, Vec<_>) = found.partition(|((_, name, _), _)| name == "*");
        for ((parent, ..), outer) in globs {
            match (parent.as_str(), outer) {
                ("rand", _) => self.0.extend(OF_RAND.map(|name| (name.to_owned(), name.to_owned()))),
                ("super", Some(outer)) => self.0.extend(outer.0.clone()),
                _ => {}
            }
        }
        // An import by name hides the same name from a glob.
        for ((parent, name, local), outer) in named {
            let of_rand = parent == "rand" && OF_RAND.contains(&name.as_str());
            let known = if of_rand || name == RUNNER || UNSEEDED.contains(&name.as_str()) {
                Some(name)
            } else if parent == "super" {
                outer.and_then(|outer| outer.0.get(&name).cloned())
            } else {
                None
            };
            match known {
                Some(known) => _ = self.0.insert(local, known),
                None => _ = self.0.remove(&local),
            }
        }
    }

    /// Takes out the names of the module's own functions, which hide those from a glob.
    fn hide(&mut self, items: &[Item]) {
        for item in items {
            if let Item::Fn(f) = item {
                self.0.remove(&f.sig.ident.to_string());
            }
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// Whether the word means [`RUNNER`].
    fn is_runner(&self, word: &str) -> bool {
        word == RUNNER || self.get(word) == Some(RUNNER)
    }
}

struct Finder {
    /// The names of each module around the current node, the nearest one last.
    modules: Vec<Imported>,
    /// Whether the current node is test code.
    test: bool,
    findings: Vec<Finding>,
    properties: Vec<FunctionLines>,
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Macro(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        _ => &[],
    }
}

// The rule reads tokens, since the body of `proptest! { .. }` is no expression.
impl<'ast> Visit<'ast> for Finder {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = self.test;
        self.test |= is_test_code(item_attrs(item));
        if let Item::Macro(item) = item
            && item.mac.path.segments.last().is_some_and(|s| s.ident == "proptest")
        {
            // Its functions are tests, as one with `#[test]` is anywhere.
            self.properties(item.mac.tokens.clone());
        } else if self.test && !matches!(item, Item::Mod(_) | Item::Impl(_) | Item::Trait(_)) {
            // Each function of a module or a block is read on its own.
            let mut own = Uses::default();
            own.visit_item(item);
            self.scan(item.to_token_stream(), &own);
        } else {
            visit::visit_item(self, item);
        }
        self.test = outer;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.as_ref().map_or(&[][..], |(_, items)| items);
        self.modules.push(Imported::of_module(&self.modules, items));
        visit::visit_item_mod(self, module);
        self.modules.pop();
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if self.test || matches!(item, ImplItem::Fn(f) if is_test_code(&f.attrs)) {
            let mut own = Uses::default();
            own.visit_impl_item(item);
            self.scan(item.to_token_stream(), &own);
        } else {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if self.test || matches!(item, TraitItem::Fn(f) if is_test_code(&f.attrs)) {
            let mut own = Uses::default();
            own.visit_trait_item(item);
            self.scan(item.to_token_stream(), &own);
        } else {
            visit::visit_trait_item(self, item);
        }
    }
}

impl Finder {
    /// Reads the body of a `proptest!` function by function, since their parameters `v in 0..9` are no Rust signature.
    fn properties(&mut self, body: TokenStream) {
        let tokens: Vec<TokenTree> = body.into_iter().collect();
        let is = |at: usize, word: &str| tokens.get(at).is_some_and(|token| token.to_string() == word);
        // The first token of the function after its doc comments, the first one after its attributes, and its `fn`.
        let (mut start, mut signature, mut keyword) = (None, None, None);
        // The first token that no scan has read, and the current one.
        let (mut unread, mut at) = (0, 0);
        while let Some(token) = tokens.get(at) {
            let span = token.span();
            if is(at, "#") {
                // `#![proptest_config(..)]` belongs to the macro. The variable replaces a seed in it, whatever the function
                // after it does, so it is read on its own.
                let inner = is(at + 1, "!");
                let end = (at + 2 + usize::from(inner)).min(tokens.len());
                if inner {
                    self.scan(tokens[unread..end].iter().cloned().collect(), &Uses::default());
                    unread = end;
                } else if !tokens[at + 1..end].iter().any(|t| t.to_string().trim_start_matches(['[', ' ']).starts_with("doc")) {
                    start.get_or_insert(span);
                }
                at = end;
                continue;
            }
            at += 1;
            let first = *signature.get_or_insert(span);
            if token.to_string() == "fn" {
                keyword.get_or_insert(span);
            }
            if let (TokenTree::Group(group), Some(keyword_span)) = (token, keyword)
                && group.delimiter() == Delimiter::Brace
            {
                self.properties.push(FunctionLines::between(start.unwrap_or(first), first, keyword_span, group.span_close()));
                let block = syn::parse2::<syn::Block>(token.clone().into());
                let mut own = Uses::default();
                if let Ok(block) = &block {
                    own.visit_block(block);
                }
                self.scan(tokens[unread..at].iter().cloned().collect(), &own);
                unread = at;
                (start, signature, keyword) = (None, None, None);
            }
        }
        self.scan(tokens[unread..].iter().cloned().collect(), &Uses::default());
    }

    /// Reads the tokens of one item, `own` being the imports inside it.
    fn scan(&mut self, item: TokenStream, own: &Uses<'_>) {
        let imported = Imported::in_function(&self.modules, &own.0);
        let mut words = Words::default();
        words.add(item);
        let mut import = false;
        for (at, (name, span)) in words.0.iter().enumerate() {
            // An import draws nothing by itself.
            import = name == "use" || import && name != ";";
            if import {
                continue;
            }
            if words.is_unseeded(at, &imported) {
                self.findings.push(finding(
                    RANDOM_SEED,
                    *span,
                    format!(
                        "`{name}` gives the test other input on every run, so it can fail a change that has nothing to do \
                         with it; write a property test, or seed the generator with a number"
                    ),
                ));
            } else if words.sets_own_seed(at, &imported) {
                self.findings.push(finding(
                    RANDOM_SEED,
                    *span,
                    format!(
                        "`{name}` gives this runner a seed that `{SEED_VARIABLE}` does not replace, so the nightly run cannot \
                         search with other input; leave the seed out, use `craft_testkit::prop::config`, or write `proptest!`"
                    ),
                ));
            }
        }
    }
}

/// The tokens of an item in order, with the brackets of its groups. Each character of an operator is one word.
#[derive(Default)]
struct Words(Vec<(String, Span)>);

impl Words {
    fn add(&mut self, tokens: TokenStream) {
        for token in tokens {
            let TokenTree::Group(group) = &token else {
                self.0.push((token.to_string(), token.span()));
                continue;
            };
            let (open, close) = match group.delimiter() {
                Delimiter::Parenthesis => ("(", ")"),
                Delimiter::Brace => ("{", "}"),
                Delimiter::Bracket => ("[", "]"),
                Delimiter::None => ("", ""),
            };
            self.0.push((open.to_owned(), group.span_open()));
            self.add(group.stream());
            self.0.push((close.to_owned(), group.span_close()));
        }
    }

    /// The word at a place, or nothing past the end.
    fn get(&self, at: usize) -> &str {
        self.0.get(at).map_or("", |(word, _)| word.as_str())
    }

    fn before(&self, at: usize, count: usize) -> &str {
        at.checked_sub(count).map_or("", |at| self.get(at))
    }

    /// The word before the `::` in front of a place, or nothing without one.
    fn owner(&self, at: usize) -> Option<&str> {
        (self.before(at, 1) == ":" && self.before(at, 2) == ":").then(|| self.before(at, 3))
    }

    /// Whether the word is a generator that the system seeds, or a call that uses one.
    fn is_unseeded(&self, at: usize, imported: &Imported) -> bool {
        let (name, before, owner) = (self.get(at), self.before(at, 1), self.owner(at));
        if UNSEEDED.contains(&name) {
            return before != "fn";
        }
        if OF_RAND.contains(&name) && owner == Some("rand") {
            return true;
        }
        let called = self.get(at + 1) == "(" || self.get(at + 1) == ":" && self.get(at + 2) == ":";
        // A method, a function of another path or a declaration has the name without the import.
        owner.is_none()
            && ![".", "fn"].contains(&before)
            && imported.get(name).is_some_and(|known| UNSEEDED.contains(&known) || called && OF_RAND.contains(&known))
    }

    /// Whether the word gives a [`RUNNER`] a seed or a generator of its own. `proptest!` puts the variable's seed over the
    /// one in its config, so a seed counts only in an item that makes a runner itself and does not read the variable.
    fn sets_own_seed(&self, at: usize, imported: &Imported) -> bool {
        match self.get(at) {
            "deterministic" | "new_with_rng" => self.owner(at).is_some_and(|owner| imported.is_runner(owner)),
            // A field with its value or an assignment, not a path or a comparison.
            "rng_seed" if [":", "="].contains(&self.get(at + 1)) && self.get(at + 2) != self.get(at + 1) => {
                self.0.iter().any(|(word, _)| imported.is_runner(word)) && !self.0.iter().any(|(word, _)| word.trim_matches('"') == SEED_VARIABLE)
            }
            _ => false,
        }
    }
}
