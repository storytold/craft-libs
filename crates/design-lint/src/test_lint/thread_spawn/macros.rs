//! The macros that give their arguments as text or tokens and run nothing.

use std::collections::HashSet;
use std::rc::Rc;

use syn::visit::{self, Visit};
use syn::{Item, ItemMacro, ItemUse};

use super::for_tests;
use super::names::{Frame, imports, leads_outside, plain, segments};
use crate::time_bounds::item_attrs;

/// The names of these macros that a file gives to macros of its own or of another library, whose arguments can run.
#[derive(Default)]
pub(super) struct Redefined(HashSet<String>);

impl Redefined {
    pub(super) fn of_file(file: &syn::File) -> Self {
        let mut redefined = Self::default();
        redefined.visit_file(file);
        redefined
    }

    /// Whether the macro that `path` names, written where the innermost of `frames` stands, gives its arguments as text or
    /// tokens.
    pub(super) fn quotes(&self, frames: &[Rc<Frame>], crate_root: bool, path: &syn::Path) -> bool {
        match segments(path).as_slice() {
            [name] => !crates_with(name).is_empty() && !self.0.contains(name),
            [owner @ .., name] if !crates_with(name).is_empty() => leads_outside(frames, crate_root, owner, |path| {
                // `use quote::quote;` leaves the crate in reach for `quote::quote!`.
                matches!(path, [krate] if crates_with(name).contains(&krate.as_str())) || is_quoting(path)
            }),
            _ => false,
        }
    }
}

impl<'ast> Visit<'ast> for Redefined {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_macro(&mut self, i: &'ast ItemMacro) {
        self.0.extend(i.ident.as_ref().map(plain));
    }

    fn visit_item_use(&mut self, i: &'ast ItemUse) {
        // `use quote;` and `use quote::{self}` name a crate, which is no macro.
        let others = imports(i).into_iter().filter(|(_, path)| path.len() > 1 && !is_quoting(path));
        self.0.extend(others.filter_map(|(name, _)| name));
    }
}

/// The crates that have a macro called `name` which gives its arguments as text or tokens.
fn crates_with(name: &str) -> &'static [&'static str] {
    match name {
        "stringify" => &["std", "core"],
        "quote" | "quote_spanned" => &["quote", "proc_macro"],
        _ => &[],
    }
}

/// Whether a path that starts at a crate names one of these macros.
fn is_quoting(path: &[String]) -> bool {
    let path = path.strip_prefix(&[String::new()]).unwrap_or(path);
    matches!(path, [krate, name] if crates_with(name).contains(&krate.as_str()))
}
