//! `contract/monitor-zoom`: a function that finds the monitor of a window reads the interface zoom.
//!
//! `craft_behavior::placement::monitor_of` compares a window with the monitors in desktop pixels. The rects of egui's
//! windows are points at the interface zoom, so a rect that is scaled by the window's scale alone finds another monitor
//! at any zoom but 100 percent. A function that calls it has to name the zoom (a word with `zoom` in it) or
//! `pixels_per_point`, which includes the zoom. `monitor_of_points` takes points at zoom 1, so the same holds for it. The
//! rule looks at the innermost function around the call and does not follow the values. Paths are resolved through the
//! `use` items of the blocks and the module around the call, and through `super` in the same file. A call inside a macro
//! is not seen.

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

/// What the `use` items of a module or a block bring in.
struct Scope {
    /// A module, which does not see the names around it.
    module: bool,
    /// Each name with its full path, and `None` for a glob import of the path.
    found: Vec<(Option<String>, Vec<String>)>,
}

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

    /// Runs `walk` in the module or the block that holds `items`, with the names that its `use` items bring in.
    fn in_scope(&mut self, module: bool, items: &mut dyn Iterator<Item = &Item>, walk: impl FnOnce(&mut Self)) {
        let mut found = Vec::new();
        for item in items {
            if let Item::Use(import) = item
                && !self.skipped(&import.attrs)
            {
                flatten_use(&mut Vec::new(), &import.tree, &mut found);
            }
        }
        self.scopes.push(Scope { module, found });
        walk(self);
        self.scopes.pop();
    }

    /// Whether `call` is a call of a lookup, by its full path or by a name the code around it imports.
    fn looks_up(&self, call: &ExprCall) -> bool {
        let Expr::Path(path) = &*call.func else { return false };
        let segments: Vec<String> = path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        self.leads_to_lookup(self.scopes.len(), &segments)
    }

    /// Whether `path` is the path of a lookup where the first `depth` scopes are around it. The innermost name counts.
    fn leads_to_lookup(&self, depth: usize, path: &[String]) -> bool {
        let Some((first, rest)) = path.split_first() else { return false };
        let around = self.scopes.get(..depth).unwrap_or_default();
        let module = around.iter().rposition(|scope| scope.module).unwrap_or(0);
        // The module around that one, without the blocks between them, whose names it does not see.
        let parent = around.iter().take(module).rposition(|scope| scope.module).map_or(0, |at| at + 1);
        let names = || around.iter().skip(module).rev().flat_map(|scope| &scope.found);
        let leads = |full: &[String]| match full {
            [up, above @ ..] if up == "super" => self.leads_to_lookup(parent, above),
            _ => is_lookup(full),
        };
        if let Some((_, full)) = names().find(|(name, _)| name.as_ref() == Some(first)) {
            return leads(&[full.as_slice(), rest].concat());
        }
        if first == "super" {
            return leads(path);
        }
        is_lookup(path) || names().filter(|(name, _)| name.is_none()).any(|(_, from)| leads(&[from.as_slice(), path].concat()))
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
