//! Type facts across the modules of a crate.
//!
//! A type is defined in one file and often implemented in others (`impl Button { .. }` in `builder.rs`, `impl Component for
//! Button` in `component.rs`). The facts are keyed by the defining crate and module path, found through the crate's module
//! index, and every file gets the facts of the names it defines, imports or implements.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use syn::Item;

use crate::resolve::{Index, Module};

use super::types::{TypeFacts, Types, add_impl, definition, registered_idents, self_name, variants_holding};

type Key = (String, Vec<String>, String);

/// The definition that `path` leads to from `module`, under the name that it has there.
fn key_of_path(index: &Index, krate: &str, module: &Module, path: &[String]) -> Option<Key> {
    let resolved = index.resolve(krate, &module.path, path)?;
    Some((resolved.krate, resolved.module, resolved.item?))
}

fn key_of(index: &Index, krate: &str, module: &Module, name: &str) -> Option<Key> {
    key_of_path(index, krate, module, &[name.to_owned()])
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
                    types.insert_holding(&module.inline, name.clone(), facts.holding.clone());
                    types.insert(name, facts.clone());
                }
            }
        }
    }
    files
}
