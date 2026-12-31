//! The macros that give their arguments as text or tokens and run nothing.

use std::collections::HashSet;
use std::rc::Rc;

use syn::visit::{self, Visit};
use syn::{Item, ItemMacro, ItemUse, Stmt};

use super::for_tests;
use super::names::{Frame, imports, leads_outside, plain, segments};
use crate::time_bounds::{item_attrs, stmt_attrs};

/// The names of these macros that a file gives to macros of its own or of another library, whose arguments can run.
pub(super) struct Redefined(HashSet<String>);

/// The macros that the code of a file outside tests names.
#[derive(Default)]
struct Macros {
    names: HashSet<String>,
    /// The imports of a single name, as in `use run as stringify;`: that name and the one it gets.
    renames: Vec<(String, String)>,
}

impl Redefined {
    pub(super) fn of_file(file: &syn::File) -> Self {
        let mut macros = Macros::default();
        macros.visit_file(file);
        let Macros { mut names, renames } = macros;
        // A rename can stand above the macro or the rename that it starts from.
        while let Some((_, name)) = renames.iter().find(|(source, name)| names.contains(source) && !names.contains(name)) {
            names.insert(name.clone());
        }
        Self(names)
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

impl<'ast> Visit<'ast> for Macros {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_impl_item_const(&mut self, i: &'ast syn::ImplItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_impl_item_const(self, i);
        }
    }

    fn visit_trait_item_const(&mut self, i: &'ast syn::TraitItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_trait_item_const(self, i);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_item_macro(&mut self, i: &'ast ItemMacro) {
        self.names.extend(i.ident.as_ref().map(plain));
    }

    fn visit_item_use(&mut self, i: &'ast ItemUse) {
        for (name, path) in imports(i) {
            let Some(name) = name else { continue };
            match path.as_slice() {
                // `use quote;` and `use quote::{self}` name a crate. Only a macro that the file names makes this a macro.
                [source] => self.renames.push((source.clone(), name)),
                [root, _] if root.is_empty() => {}
                path if is_quoting(path) => {}
                _ => {
                    self.names.insert(name);
                }
            }
        }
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
