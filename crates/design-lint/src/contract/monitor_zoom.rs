//! `contract/monitor-zoom`: a function that finds the monitor of a window reads the interface zoom.
//!
//! `craft_behavior::placement::monitor_of` compares a window with the monitors in desktop pixels. The rects of egui's
//! windows are points at the interface zoom, so a rect that is scaled by the window's scale alone finds another monitor
//! at any zoom but 100 percent. A function that calls it has to name the zoom (a word with `zoom` in it) or
//! `pixels_per_point`, which includes the zoom. `monitor_of_points` takes points at zoom 1, so the same holds for it. The
//! rule looks at the innermost function around the call and does not follow the values. Paths are resolved through the
//! `use` items of the blocks and the module around the call, also where one of them names another, and through `self` and
//! `super` in the same file. An item of the file's own hides what a glob import, or a block or module further out, brings
//! in under its name. A call inside a macro is not seen.

use std::collections::HashSet;

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, Item};

use crate::report::Finding;
use crate::rules::{flatten_use, is_test_attr};
use crate::time_bounds::item_attrs;

use super::Cx;

/// A lookup of a window's monitor leaves out the interface zoom.
pub const ID: &str = "contract/monitor-zoom";

/// The functions that find a window's monitor, and the crate and the module they are in.
const LOOKUPS: [&str; 2] = ["monitor_of", "monitor_of_points"];
const CRATE: &str = "craft_behavior";
const MODULE: &str = "placement";

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    if cx.scope.layer(cx.path).is_none() || (!cx.include_tests && cx.file.attrs.iter().any(is_test_attr)) {
        return;
    }
    let mut lookups = Lookups { cx, out, scopes: Vec::new(), zoomed: false };
    lookups.in_scope(true, &mut cx.file.items.iter(), |walk| walk.visit_file(cx.file));
}

/// The names of a module or a block.
struct Scope {
    /// A module, which does not see the names around it.
    module: bool,
    /// What the `use` items bring in: each name with the path it stands for, and `None` for a glob import of the path.
    found: Vec<(Option<String>, Vec<String>)>,
    /// The functions, constants and statics that are defined there.
    values: HashSet<String>,
    /// The modules and types that are defined there.
    types: HashSet<String>,
}

impl Scope {
    /// Notes the name that `item` defines, if any.
    fn define(&mut self, item: &Item) {
        let (names, name) = match item {
            Item::Fn(item) => (&mut self.values, &item.sig.ident),
            Item::Const(item) => (&mut self.values, &item.ident),
            Item::Static(item) => (&mut self.values, &item.ident),
            Item::Mod(item) => (&mut self.types, &item.ident),
            Item::Struct(item) => (&mut self.types, &item.ident),
            Item::Enum(item) => (&mut self.types, &item.ident),
            Item::Union(item) => (&mut self.types, &item.ident),
            Item::Trait(item) => (&mut self.types, &item.ident),
            Item::Type(item) => (&mut self.types, &item.ident),
            _ => return,
        };
        names.insert(name.to_string());
    }

    /// Whether an item defined there has the name `first`: a value when the path ends with it (`last`), else a module or
    /// a type.
    fn defines(&self, first: &str, last: bool) -> bool {
        if last { self.values.contains(first) } else { self.types.contains(first) }
    }
}

/// The imports that a path was resolved through: the place of the scope, and the name, or `None` for its glob imports.
type Used = Vec<(usize, Option<String>)>;

/// Whether `path` is the full path of a lookup.
fn is_lookup(path: &[String]) -> bool {
    matches!(path, [.., krate, module, name] if krate == CRATE && module == MODULE && LOOKUPS.contains(&name.as_str()))
}

/// Finds the calls of the lookup in functions that do not name the zoom.
struct Lookups<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// The modules and blocks around the code being read, the outermost first.
    scopes: Vec<Scope>,
    /// The function around the code being read names the zoom.
    zoomed: bool,
}

impl Lookups<'_, '_> {
    fn skipped(&self, attrs: &[syn::Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    /// Runs `walk` in a function that names the zoom when `words` found it there.
    fn in_fn(&mut self, words: Words, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.zoomed, words.zoom);
        walk(self);
        self.zoomed = around;
    }

    /// Runs `walk` in the module or the block that holds `items`, with the names that they bring in and define.
    fn in_scope(&mut self, module: bool, items: &mut dyn Iterator<Item = &Item>, walk: impl FnOnce(&mut Self)) {
        let mut scope = Scope { module, found: Vec::new(), values: HashSet::new(), types: HashSet::new() };
        for item in items {
            if self.skipped(item_attrs(item)) {
                continue;
            }
            if let Item::Use(import) = item {
                flatten_use(&mut Vec::new(), &import.tree, &mut scope.found);
            } else {
                scope.define(item);
            }
        }
        self.scopes.push(scope);
        walk(self);
        self.scopes.pop();
    }

    /// Whether `call` is a call of a lookup, by its full path or by a name the code around it imports.
    fn looks_up(&self, call: &ExprCall) -> bool {
        let Expr::Path(path) = &*call.func else { return false };
        let segments: Vec<String> = path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        self.leads_to_lookup(self.scopes.len(), &segments, &mut Used::new())
    }

    /// Whether `path` is the path of a lookup where the first `depth` scopes are around it. The innermost name counts: in
    /// each scope an import or an item by that name comes before the glob imports. `used` has the imports on the way to
    /// `path`. A named import, and the glob imports of one scope, count once on a way, so imports that name each other come
    /// to an end.
    fn leads_to_lookup(&self, depth: usize, path: &[String], used: &mut Used) -> bool {
        if is_lookup(path) {
            return true;
        }
        let Some((first, rest)) = path.split_first() else { return false };
        let around = self.scopes.get(..depth).unwrap_or_default();
        let module = around.iter().rposition(|scope| scope.module).unwrap_or(0);
        if first == "self" {
            return self.leads_to_lookup(depth.min(module + 1), rest, used);
        }
        if first == "super" {
            // The module around that one, without the blocks between them, whose names it does not see.
            let parent = around.iter().take(module).rposition(|scope| scope.module).map_or(0, |at| at + 1);
            return self.leads_to_lookup(parent, rest, used);
        }
        for (at, scope) in around.iter().enumerate().skip(module).rev() {
            let named = (at, Some(first.clone()));
            if !used.contains(&named) {
                if let Some((name, full)) = scope.found.iter().find(|(name, _)| name.as_ref() == Some(first)) {
                    return self.leads_through((at, name), &[full.as_slice(), rest].concat(), used);
                }
                if scope.defines(first, rest.is_empty()) {
                    return false;
                }
            }
            let mut globs = scope.found.iter().filter(|(name, _)| name.is_none());
            if !used.contains(&(at, None)) && globs.any(|(_, from)| self.leads_through((at, &None), &[from.as_slice(), path].concat(), used)) {
                return true;
            }
        }
        false
    }

    /// Whether `path`, for which an import named `name` of the scope at `at` stands, is the path of a lookup there.
    fn leads_through(&self, (at, name): (usize, &Option<String>), path: &[String], used: &mut Used) -> bool {
        used.push((at, name.clone()));
        let leads = self.leads_to_lookup(at + 1, path, used);
        used.pop();
        leads
    }
}

/// Reads the words of one function: not those of an item inside it, which has its own, and not those of an attribute or
/// a doc comment.
#[derive(Default)]
struct Words {
    /// A word names the interface zoom.
    zoom: bool,
}

impl Words {
    fn of(read: impl FnOnce(&mut Self)) -> Self {
        let mut words = Self::default();
        read(&mut words);
        words
    }
}

impl<'ast> Visit<'ast> for Words {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_ident(&mut self, word: &'ast syn::Ident) {
        self.zoom |= is_zoom(word);
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        self.zoom |= names_zoom(call.tokens.clone());
        visit::visit_macro(self, call);
    }
}

impl<'ast> Visit<'ast> for Lookups<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if !self.skipped(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.as_ref().map(|(_, items)| items.as_slice()).unwrap_or_default();
        self.in_scope(true, &mut items.iter(), |walk| visit::visit_item_mod(walk, module));
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let mut items = block.stmts.iter().filter_map(|stmt| if let syn::Stmt::Item(item) = stmt { Some(item) } else { None });
        self.in_scope(false, &mut items, |walk| visit::visit_block(walk, block));
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.in_fn(Words::of(|words| visit::visit_item_fn(words, function)), |walk| visit::visit_item_fn(walk, function));
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if !self.skipped(&method.attrs) {
            self.in_fn(Words::of(|words| visit::visit_impl_item_fn(words, method)), |walk| visit::visit_impl_item_fn(walk, method));
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        if !self.skipped(&method.attrs) {
            self.in_fn(Words::of(|words| visit::visit_trait_item_fn(words, method)), |walk| visit::visit_trait_item_fn(walk, method));
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if !self.zoomed && self.looks_up(call) {
            let message = "the monitors are compared without the interface zoom, and a window's rect is in points at that zoom; \
                           scale the rect by the zoom too, or call `WindowHost::monitor_showing`"
                .to_owned();
            self.cx.flag_span(self.out, ID, ID, syn::spanned::Spanned::span(&call.func), message);
        }
        visit::visit_expr_call(self, call);
    }
}

/// Whether the code in `tokens` has a word that names the interface zoom.
fn names_zoom(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Group(group) => names_zoom(group.stream()),
        TokenTree::Ident(word) => is_zoom(&word),
        _ => false,
    })
}

/// Whether `word` names the interface zoom or a scale that includes it.
fn is_zoom(word: &syn::Ident) -> bool {
    word == "pixels_per_point" || word.to_string().contains("zoom")
}
