//! Type facts across the modules of a crate.
//!
//! A type is defined in one file and often implemented in others (`impl Button { .. }` in `builder.rs`, `impl Component for
//! Button` in `component.rs`). The facts are keyed by the defining crate and module path, found through the crate's module
//! index, and every file gets the facts of the names it defines, imports or implements.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};
use syn::{Block, Item, ItemImpl, ItemMod, Macro};

use crate::resolve::{Index, Module};
use crate::rules::is_test_attr;
use crate::test_lint::{evaluated_macro_args, type_path};
use crate::time_bounds::item_attrs;

use super::bindings::matched;
use super::types::{
    Definition, Home, Imports, TypeFacts, Types, add_impl, definition, imported, items_of, registered_idents, segments, self_name, through_imports,
    variants_holding,
};

type Key = (String, Vec<String>, String);

/// The definition that `path` leads to from `module`, under the name that it has there.
fn key_of_path(index: &Index, krate: &str, module: &Module, path: &[String]) -> Option<Key> {
    let resolved = index.resolve(krate, &module.path, path)?;
    Some((resolved.krate, resolved.module, resolved.item?))
}

fn key_of(index: &Index, krate: &str, module: &Module, name: &str) -> Option<Key> {
    key_of_path(index, krate, module, &[name.to_owned()])
}

/// The names of a module, the types of its `impl` blocks, and the types whose variants and functions its code names.
#[derive(Default)]
struct Written {
    paths: HashSet<Vec<String>>,
    /// What the `use` items of each block around the code being read bring in, the innermost last.
    blocks: Vec<Imports>,
}

impl Written {
    fn of(index: &Index, module: &Module) -> HashSet<Vec<String>> {
        let mut written = Self::default();
        // The index has the names that the module itself imports.
        index.items(module).into_iter().for_each(|item| written.visit_item(item));
        let Self { mut paths, .. } = written;
        paths.extend(module.names.keys().map(|name| vec![name.clone()]));
        paths
    }

    /// Adds `path` as it is written and as the imports of the blocks around it spell it out.
    fn add(&mut self, path: Vec<String>) {
        let spelled_out = self.blocks.iter().rev().fold(path.clone(), |path, imports| through_imports(imports, path, &|_| false));
        self.paths.extend([path, spelled_out]);
    }
}

impl<'ast> Visit<'ast> for Written {
    // A module has facts of its own.
    fn visit_item_mod(&mut self, _: &'ast ItemMod) {}

    fn visit_item_impl(&mut self, block: &'ast ItemImpl) {
        if let Some(path) = type_path(&block.self_ty) {
            self.add(path);
        }
        visit::visit_item_impl(self, block);
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let imports = items_of(block).filter(|item| !item_attrs(item).iter().any(is_test_attr));
        let imports = imports.filter_map(|item| if let Item::Use(import) = item { Some(imported(import)) } else { None });
        self.blocks.push(imports.flatten().collect());
        visit::visit_block(self, block);
        self.blocks.pop();
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let mut of = segments(path);
        of.pop();
        // The name of a module starts with a small letter.
        if of.last().is_some_and(|name| name != "Self" && name.starts_with(char::is_uppercase)) {
            self.add(of);
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.is_ident("matches")
            && let Ok((value, pat, guard)) = mac.parse_body_with(matched)
        {
            self.visit_expr(&value);
            self.visit_pat(&pat);
            guard.iter().for_each(|guard| self.visit_expr(guard));
        } else {
            evaluated_macro_args(mac).iter().for_each(|arg| self.visit_expr(arg));
        }
    }
}

/// The facts each file of the index's crates sees, by file path as `rel` shows it.
pub(crate) fn build(index: &Index, rel: &dyn Fn(&Path) -> PathBuf) -> BTreeMap<PathBuf, Types> {
    let mut defs: HashMap<Key, TypeFacts> = HashMap::new();
    for (krate, tree) in &index.trees {
        for module in tree.modules.values() {
            for item in index.items(module) {
                let Some((name, mut facts)) = definition(item) else { continue };
                let key = (krate.clone(), module.path.clone(), name);
                if let Item::Enum(item) = item {
                    facts.holding = variants_holding(item, &|path| key_of_path(index, krate, module, path).as_ref() == Some(&key));
                }
                defs.insert(key, facts);
            }
        }
    }
    for (krate, tree) in &index.trees {
        for module in tree.modules.values() {
            for item in index.items(module) {
                if let Item::Impl(imp) = item
                    && let Some(name) = self_name(imp)
                    && let Some(facts) = key_of(index, krate, module, &name).and_then(|k| defs.get_mut(&k))
                {
                    add_impl(facts, imp);
                }
            }
        }
    }
    for (krate, tree) in &index.trees {
        for module in tree.modules.values() {
            for name in registered_idents(index.items(module)) {
                if let Some(facts) = key_of(index, krate, module, &name).and_then(|k| defs.get_mut(&k)) {
                    facts.registered = true;
                }
            }
        }
    }
    let mut files: BTreeMap<PathBuf, Types> = BTreeMap::new();
    for (krate, tree) in &index.trees {
        for module in tree.modules.values() {
            let types = files.entry(rel(&module.file)).or_default();
            let impl_names = index.items(module).into_iter().filter_map(|i| if let Item::Impl(imp) = i { self_name(imp) } else { None });
            for name in module.names.keys().cloned().chain(impl_names) {
                if let Some(facts) = key_of(index, krate, module, &name).and_then(|k| defs.get(&k)) {
                    types.insert(name, facts.clone());
                }
            }
            for path in Written::of(index, module) {
                let Some(key) = key_of_path(index, krate, module, &path) else { continue };
                if let Some(facts) = defs.get(&key) {
                    let (krate, module_path, name) = key;
                    let definition = Definition { home: Home::Crate(krate, module_path, name), holding: facts.holding.clone() };
                    types.insert_definition(&module.inline, path.join("::"), definition);
                }
            }
        }
    }
    files
}
