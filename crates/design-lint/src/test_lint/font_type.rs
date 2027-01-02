//! `api/font-type`: a public function whose signature names a type of a font crate.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{ImplItemFn, Item, ItemImpl, ItemMod, ItemTrait, Signature, TraitItemFn, Visibility};

use super::{FONT_TYPE, finding, for_tests, type_name};
use crate::report::Finding;
use crate::rules::flatten_use;
use crate::time_bounds::item_attrs;

/// The crates whose types differ from one version to the next. `craft_skrifa` is the copy of skrifa in `vendor`.
const FONT_CRATES: [&str; 7] = ["skrifa", "craft_skrifa", "harfrust", "read_fonts", "write_fonts", "font_types", "fontique"];

/// The public functions that take or return such a type on purpose, by file. A method has its type in front.
const ALLOWED: [(&str, &[&str]); 5] = [
    // The tables of a face that the catalog loaded, for a caller that reads more than the catalog does.
    ("crates/font-catalog/src/face_data.rs", &["FaceData::skrifa"]),
    ("crates/font-catalog/src/outline.rs", &["FontOutline::metrics"]),
    // The process's one collection of the system's fonts, which a text layout of the app shares.
    ("crates/font-catalog/src/system.rs", &["collection"]),
    // Both crates work on a font that the caller has open in skrifa.
    ("crates/font-cmap/src/character_map.rs", &["CharacterMap::new", "CharacterMap::map"]),
    (
        "crates/font-instructions/src/lib.rs",
        &[
            "FaceOutlines::new",
            "FaceOutlines::with_programs",
            "FaceOutlines::font",
            "FaceOutlines::location",
            "FaceOutlines::draw",
            "FaceOutlines::draw_within",
            "FaceOutlines::program_points",
            "FaceOutlines::is_over_limit",
        ],
    ),
];

/// The functions of the file at `path` that [`ALLOWED`] lists.
fn allowed(path: &Path) -> &'static [&'static str] {
    ALLOWED.iter().find(|(file, _)| path == Path::new(file)).map_or(&[][..], |(_, functions)| *functions)
}

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str, path: &Path) -> bool {
    FONT_CRATES.iter().any(|font| src.contains(font)) || !allowed(path).is_empty()
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File, path: &Path) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut functions = Functions { modules: Vec::new(), owner: None, found: Vec::new() };
    functions.in_module(&tree.items, Shown::All);
    let allowed = allowed(path);
    let gone = allowed.iter().filter(|listed| !functions.found.iter().any(|found| found.name == **listed)).map(|listed| {
        let message = format!("`{listed}` is no public function with a type of a font crate; take it off the list in `test_lint/font_type.rs`");
        Finding::new(FONT_TYPE, 1, 1, 1, message)
    });
    let new = functions.found.iter().filter(|found| !allowed.contains(&found.name.as_str())).map(|found| {
        let Found { name, span, font } = found;
        finding(
            FONT_TYPE,
            *span,
            format!(
                "`{name}` is public and its signature names a type of `{font}`, so every caller needs the same version of that crate; \
                 take the bytes of the font or a type of this crate, or list the function in `test_lint/font_type.rs`"
            ),
        )
    });
    gone.chain(new).collect()
}

/// A public function with a type of a font crate in its signature.
struct Found {
    name: String,
    span: proc_macro2::Span,
    /// The font crate.
    font: &'static str,
}

/// The last segment of a path that stands for every public item.
const GLOB: &str = "*";

/// The public items of a module that code outside the file can name.
enum Shown {
    All,
    /// Those at these paths, which start in the module and can end in [`GLOB`].
    Paths(Vec<Vec<String>>),
}

/// What a module brings in and defines.
struct Module {
    shown: Shown,
    /// The paths behind each name that a `use` item brings in: more than one when each is for another system.
    imports: HashMap<String, Vec<Vec<String>>>,
    /// The names and the paths of its `pub use` items. A glob has no name.
    reexports: Vec<(Option<String>, Vec<String>)>,
    /// The types and traits that are not `pub`.
    private: Vec<String>,
}

impl Module {
    fn of(items: &[Item], shown: Shown) -> Self {
        let mut module = Self { shown, imports: HashMap::new(), reexports: Vec::new(), private: Vec::new() };
        for item in items {
            let (vis, name) = match item {
                Item::Use(import) => {
                    if for_tests(&import.attrs) {
                        continue;
                    }
                    let mut names = Vec::new();
                    flatten_use(&mut Vec::new(), &import.tree, &mut names);
                    for (name, mut path) in names {
                        if path.first().is_some_and(|first| first == "self") {
                            path.remove(0);
                        }
                        if let Some(name) = &name {
                            module.imports.entry(name.clone()).or_default().push(path.clone());
                        }
                        if is_public(&import.vis) {
                            module.reexports.push((name, path));
                        }
                    }
                    continue;
                }
                Item::Struct(item) => (&item.vis, &item.ident),
                Item::Enum(item) => (&item.vis, &item.ident),
                Item::Union(item) => (&item.vis, &item.ident),
                Item::Trait(item) => (&item.vis, &item.ident),
                _ => continue,
            };
            if !is_public(vis) {
                module.private.push(name.to_string());
            }
        }
        module
    }

    /// Whether code outside the file can name the public item `name`.
    fn shows(&self, name: &str) -> bool {
        match &self.shown {
            Shown::All => true,
            Shown::Paths(paths) => paths.iter().any(|path| matches!(path.as_slice(), [only] if only == name || only == GLOB)),
        }
    }

    /// What code outside the file can name of the module `child` in this one.
    fn shown_of(&self, child: &ItemMod) -> Shown {
        let name = child.ident.to_string();
        if is_public(&child.vis) && self.shows(&name) {
            return Shown::All;
        }
        let mut reached: Vec<Vec<String>> = Vec::new();
        if let Shown::Paths(paths) = &self.shown {
            reached.extend(paths.iter().cloned());
        }
        for (bound, path) in &self.reexports {
            match (bound, &self.shown) {
                (Some(bound), _) => reached.extend(self.shows(bound).then(|| path.clone())),
                (None, Shown::All) => reached.push([path.as_slice(), &[GLOB.to_owned()]].concat()),
                // The glob can bring in each name that is asked of this module.
                (None, Shown::Paths(paths)) => reached.extend(paths.iter().map(|asked| [path.as_slice(), asked].concat())),
            }
        }
        let inside = reached.into_iter().filter(|path| path.len() > 1 && path[0] == name);
        Shown::Paths(inside.map(|path| path[1..].to_vec()).collect())
    }
}

/// The font crate that `path` leads to from the innermost of `modules`. `seen` has the names that were followed in each
/// module, so names that lead to each other end.
fn font_crate(modules: &[Module], path: &[String], seen: &mut HashSet<(usize, String)>) -> Option<&'static str> {
    let (first, rest) = path.split_first()?;
    match first.as_str() {
        "self" => return font_crate(modules, rest, seen),
        "super" => return font_crate(modules.split_last()?.1, rest, seen),
        _ => {}
    }
    let imports = modules.last()?.imports.get(first);
    match imports.filter(|_| seen.insert((modules.len(), first.clone()))) {
        Some(paths) => paths.iter().find_map(|path| font_crate(modules, path, seen)),
        None => FONT_CRATES.into_iter().find(|font| font == first),
    }
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

struct Functions {
    /// The modules around the code being read, the innermost last.
    modules: Vec<Module>,
    /// The type or the trait whose functions are read.
    owner: Option<String>,
    found: Vec<Found>,
}

impl Functions {
    fn in_module(&mut self, items: &[Item], shown: Shown) {
        self.modules.push(Module::of(items, shown));
        for item in items {
            self.visit_item(item);
        }
        self.modules.pop();
    }

    fn in_type(&mut self, owner: Option<String>, walk: impl FnOnce(&mut Self)) {
        let hidden = |module: &Module, owner: &String| module.private.contains(owner) || !module.shows(owner);
        let private = owner.as_ref().is_some_and(|owner| self.modules.last().is_some_and(|module| hidden(module, owner)));
        if !private {
            self.owner = owner;
            walk(self);
            self.owner = None;
        }
    }

    fn signature(&mut self, sig: &Signature) {
        let mut types = Types { modules: &self.modules, font: None };
        types.visit_signature(sig);
        if let Some(font) = types.font {
            let name = self.owner.as_ref().map_or_else(|| sig.ident.to_string(), |owner| format!("{owner}::{}", sig.ident));
            self.found.push(Found { name, span: sig.ident.span(), font });
        }
    }
}

impl<'ast> Visit<'ast> for Functions {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let Some((_, items)) = &module.content else { return };
        let shown = self.modules.last().map_or(Shown::All, |around| around.shown_of(module));
        if !matches!(&shown, Shown::Paths(paths) if paths.is_empty()) {
            self.in_module(items, shown);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        let shown = self.modules.last().is_some_and(|module| module.shows(&function.sig.ident.to_string()));
        if is_public(&function.vis) && shown {
            self.signature(&function.sig);
        }
    }

    // The signatures of a trait's functions are the trait's, which may be one of the font crate.
    fn visit_item_impl(&mut self, block: &'ast ItemImpl) {
        if block.trait_.is_none() {
            self.in_type(type_name(&block.self_ty), |walk| visit::visit_item_impl(walk, block));
        }
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        if is_public(&item.vis) {
            self.in_type(Some(item.ident.to_string()), |walk| visit::visit_item_trait(walk, item));
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        if is_public(&method.vis) && !for_tests(&method.attrs) {
            self.signature(&method.sig);
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        if !for_tests(&method.attrs) {
            self.signature(&method.sig);
        }
    }
}

/// Looks for a type or a trait of a font crate in a signature.
struct Types<'a> {
    /// The modules around the signature, the innermost last.
    modules: &'a [Module],
    font: Option<&'static str>,
}

impl<'ast> Visit<'ast> for Types<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let names: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        self.font = self.font.or_else(|| font_crate(self.modules, &names, &mut HashSet::new()));
        visit::visit_path(self, path);
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listed file that is gone or moved would leave a place where a new function passes.
    #[test]
    fn every_listed_function_still_names_a_font_type() {
        let root = craft_testkit::fixtures::workspace_root().unwrap();
        for (file, _) in ALLOWED {
            let src = std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            let found = check(&syn::parse_file(&src).unwrap(), Path::new(file));
            assert!(found.is_empty(), "{file}: {found:?}");
        }
    }
}
