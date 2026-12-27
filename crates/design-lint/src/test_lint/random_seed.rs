//! `test/random-seed`: test code that draws other input on every run, or that `PROPTEST_RNG_SEED` cannot reach.

use std::collections::HashSet;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::visit::{self, Visit};
use syn::{Attribute, ImplItem, Item, ItemUse, TraitItem};

use super::{RANDOM_SEED, finding, imports, is_test_code};
use crate::report::Finding;

/// The variable that sets the seed of every property test.
const SEED_VARIABLE: &str = "PROPTEST_RNG_SEED";

/// The names in `rand` and its parts for a generator that the system seeds, whatever path they come by.
const UNSEEDED: [&str; 6] = ["thread_rng", "from_entropy", "from_os_rng", "try_from_os_rng", "OsRng", "SysRng"];

/// The functions of `rand` that use the thread's generator or make one that the system seeds. Other code has functions
/// of these names, so they count by the path `rand::` or an import from it.
const OF_RAND: [&str; 8] = ["rng", "make_rng", "random", "random_iter", "random_range", "random_bool", "random_ratio", "fill"];

/// The findings of one file. `test_file` makes the whole file test code.
pub(super) fn check(src: &str, tree: &syn::File, test_file: bool) -> Vec<Finding> {
    if !["rand::", "TestRunner"].iter().chain(&UNSEEDED).any(|word| src.contains(word)) {
        return Vec::new();
    }
    let mut finder = Finder { imported: Imported::of_module(&tree.items).0, test: test_file, findings: Vec::new() };
    finder.visit_file(tree);
    finder.findings
}

/// The names that imports give the functions [`OF_RAND`].
#[derive(Default)]
struct Imported(HashSet<String>);

impl Imported {
    /// The imports of a module itself, without those in its functions and modules.
    fn of_module(items: &[Item]) -> Self {
        let mut imported = Self::default();
        for item in items {
            if let Item::Use(item) = item {
                imported.visit_item_use(item);
            }
        }
        imported
    }
}

impl<'ast> Visit<'ast> for Imported {
    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        for (parent, name, local) in imports(&item.tree, "") {
            if parent == "rand" && OF_RAND.contains(&name.as_str()) {
                self.0.insert(local);
            }
        }
    }
}

struct Finder {
    /// The names of [`Imported`] in the modules around the current node.
    imported: HashSet<String>,
    /// Whether the current node is test code.
    test: bool,
    findings: Vec<Finding>,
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
        // Each function of a module or a block is read on its own.
        if self.test && !matches!(item, Item::Mod(_) | Item::Impl(_) | Item::Trait(_)) {
            let mut own = Imported::default();
            own.visit_item(item);
            self.scan(item, own);
        } else {
            visit::visit_item(self, item);
        }
        self.test = outer;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.as_ref().map_or(&[][..], |(_, items)| items);
        // A module inside can take the outer names with `use super::*`.
        let outer = self.imported.clone();
        self.imported.extend(Imported::of_module(items).0);
        visit::visit_item_mod(self, module);
        self.imported = outer;
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if self.test || matches!(item, ImplItem::Fn(f) if is_test_code(&f.attrs)) {
            let mut own = Imported::default();
            own.visit_impl_item(item);
            self.scan(item, own);
        } else {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if self.test || matches!(item, TraitItem::Fn(f) if is_test_code(&f.attrs)) {
            let mut own = Imported::default();
            own.visit_trait_item(item);
            self.scan(item, own);
        } else {
            visit::visit_trait_item(self, item);
        }
    }
}

impl Finder {
    /// Reads one item, `own` being the imports inside it.
    fn scan(&mut self, item: &impl ToTokens, own: Imported) {
        let mut words = Words::default();
        words.add(item.to_token_stream());
        let mut import = false;
        for (at, (name, span)) in words.0.iter().enumerate() {
            // An import draws nothing by itself.
            import = name == "use" || import && name != ";";
            if import {
                continue;
            }
            if words.is_unseeded(at, |name| self.imported.contains(name) || own.0.contains(name)) {
                self.findings.push(finding(
                    RANDOM_SEED,
                    *span,
                    format!(
                        "`{name}` gives the test other input on every run, so it can fail a change that has nothing to do \
                         with it; write a property test, or seed the generator with a number"
                    ),
                ));
            } else if words.sets_own_seed(at) {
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

    /// Whether the word follows `owner::`.
    fn is_in(&self, at: usize, owner: &str) -> bool {
        self.before(at, 1) == ":" && self.before(at, 2) == ":" && self.before(at, 3) == owner
    }

    /// Whether the word is a generator that the system seeds, or a call that uses one. `imported` tells whether a name
    /// comes from an import of [`OF_RAND`].
    fn is_unseeded(&self, at: usize, imported: impl Fn(&str) -> bool) -> bool {
        let (name, before) = (self.get(at), self.before(at, 1));
        if UNSEEDED.contains(&name) {
            return before != "fn";
        }
        let called = self.get(at + 1) == "(" || self.get(at + 1) == ":" && self.get(at + 2) == ":";
        OF_RAND.contains(&name) && self.is_in(at, "rand") || called && imported(name) && ![".", ":", "fn"].contains(&before)
    }

    /// Whether the word gives a `TestRunner` a seed or a generator of its own. `proptest!` puts the variable's seed over the
    /// one in its config, so a seed counts only in an item that makes a runner itself and does not read the variable.
    fn sets_own_seed(&self, at: usize) -> bool {
        match self.get(at) {
            "deterministic" | "new_with_rng" => self.is_in(at, "TestRunner"),
            // A field with its value or an assignment, not a path or a comparison.
            "rng_seed" if [":", "="].contains(&self.get(at + 1)) && self.get(at + 2) != self.get(at + 1) => {
                let names = |name: &str| self.0.iter().any(|(word, _)| word.trim_matches('"') == name);
                names("TestRunner") && !names(SEED_VARIABLE)
            }
            _ => false,
        }
    }
}
