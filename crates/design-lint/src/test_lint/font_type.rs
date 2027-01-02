//! `api/font-type`: a public function whose signature names a type of a font crate.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{GenericParam, Generics, ImplItemFn, Item, ItemImpl, ItemMod, ItemTrait, Signature, TraitItemFn, Type, Visibility};

use super::{FONT_TYPE, finding, for_tests};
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

/// The findings of a file that ships. `crate_root` tells whether `crate::` names the items of this file.
pub(super) fn check(tree: &syn::File, path: &Path, crate_root: bool) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut functions = Functions { crate_root, modules: Vec::new(), owner: None, generics: Vec::new(), found: Vec::new() };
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

/// The first segment of a path that starts with `::`, so its next segment is a crate.
const ABSOLUTE: &str = "::";

/// The public items of a module that code outside the file can name.
enum Shown {
    All,
    /// Those at these paths, which start in the module and can end in [`GLOB`].
    Paths(Vec<Vec<String>>),
}

/// What a module brings in and defines.
struct Module {
    /// It is the root of its crate, which `crate::` names.
    crate_root: bool,
    shown: Shown,
    /// The paths behind each name that a `use` item brings in: more than one when each is for another system.
    imports: HashMap<String, Vec<Vec<String>>>,
    /// The names and the paths of its `pub use` items. A glob has no name.
    reexports: Vec<(Option<String>, Vec<String>)>,
    /// The types and traits that are not `pub`.
    private: Vec<String>,
    /// The modules in this one. A path that starts at one of them leads to no crate.
    children: Vec<String>,
}

impl Module {
    fn of(items: &[Item], shown: Shown, crate_root: bool) -> Self {
        let (reexports, private, children) = (Vec::new(), Vec::new(), Vec::new());
        let mut module = Self { crate_root, shown, imports: HashMap::new(), reexports, private, children };
        for item in items {
            let (vis, name) = match item {
                Item::Use(import) => {
                    if for_tests(&import.attrs) {
                        continue;
                    }
                    let mut names = Vec::new();
                    let mut start: Vec<String> = import.leading_colon.iter().map(|_| ABSOLUTE.to_owned()).collect();
                    flatten_use(&mut start, &import.tree, &mut names);
                    for (name, mut path) in names {
                        if path.first().is_some_and(|first| first == "self" || crate_root && first == "crate") {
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
                Item::Mod(child) => {
                    if !for_tests(&child.attrs) {
                        module.children.push(child.ident.to_string());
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

/// A path and the modules around its start, the innermost last.
type End<'m> = (&'m [Module], Vec<String>);

/// The paths that `path` leads to from the innermost of `modules` through the imports. There is more than one when a name has
/// an import for each system.
fn ends<'m>(modules: &'m [Module], path: &[String]) -> Vec<End<'m>> {
    let mut out = Vec::new();
    follow(modules, path, &mut HashSet::new(), &mut out);
    out
}

/// Adds the [`ends`] of `path` to `out`. `seen` has the names that were followed in each module, so names that lead to each
/// other end.
fn follow<'m>(modules: &'m [Module], path: &[String], seen: &mut HashSet<(usize, String)>, out: &mut Vec<End<'m>>) {
    let (Some((module, around)), Some((first, rest))) = (modules.split_last(), path.split_first()) else { return };
    match first.as_str() {
        "self" => return follow(modules, rest, seen, out),
        "super" => return follow(around, rest, seen, out),
        "crate" if modules[0].crate_root => return follow(&modules[..1], rest, seen, out),
        _ => {}
    }
    match module.imports.get(first).filter(|_| seen.insert((modules.len(), first.clone()))) {
        Some(paths) => paths.iter().for_each(|path| follow(modules, &[path.as_slice(), rest].concat(), seen, out)),
        None => out.push((modules, path.to_vec())),
    }
}

/// Whether code outside the file can name the type or trait at `path`, which the innermost of `modules` names. Where the path
/// leads through a module that is not around the code, the last name of `path` decides.
fn shows_type(modules: &[Module], path: &[String]) -> bool {
    let (Some(module), Some(written)) = (modules.last(), path.last()) else { return true };
    let ends = ends(modules, path);
    // The path leaves the file.
    if ends.is_empty() {
        return module.shows(written);
    }
    ends.iter().any(|(at, end)| match (at.last(), end.as_slice()) {
        (Some(home), [name]) => home.shows(name) && !home.private.contains(name) || is_reexported(at, home, end),
        _ => module.shows(written),
    })
}

/// Whether a `pub use` of the module `home`, the innermost of `modules`, gives the type at `end` a name that code outside the
/// file can use.
fn is_reexported(modules: &[Module], home: &Module, end: &[String]) -> bool {
    let shown = home.reexports.iter().filter(|(bound, _)| bound.as_ref().is_some_and(|bound| home.shows(bound)));
    shown.flat_map(|(_, path)| ends(modules, path)).any(|(at, path)| at.len() == modules.len() && path == end)
}

/// The font crate that `path` leads to from the innermost of `modules`.
fn font_crate(modules: &[Module], path: &[String]) -> Option<&'static str> {
    ends(modules, path).iter().find_map(|(at, path)| {
        let name = match path.as_slice() {
            [start, name, ..] if start == ABSOLUTE => name,
            [name, ..] if !at.last()?.children.contains(name) => name,
            _ => return None,
        };
        FONT_CRATES.into_iter().find(|font| font == name)
    })
}

/// The path of a type, also behind a reference; `None` for a type without one.
pub(crate) fn type_path(ty: &Type) -> Option<Vec<String>> {
    match ty {
        Type::Path(ty) => Some(ty.path.segments.iter().map(|segment| segment.ident.to_string()).collect()),
        Type::Reference(ty) => type_path(&ty.elem),
        _ => None,
    }
}

/// The names of the types among `generics`. A constant hides no type of its name.
fn generic_names(generics: &Generics) -> impl Iterator<Item = String> {
    generics.params.iter().filter_map(|param| if let GenericParam::Type(param) = param { Some(param.ident.to_string()) } else { None })
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

struct Functions {
    /// Whether the file is the root of its crate.
    crate_root: bool,
    /// The modules around the code being read, the innermost last.
    modules: Vec<Module>,
    /// The type or the trait whose functions are read.
    owner: Option<String>,
    /// The generic parameters of the `impl` or the trait whose functions are read.
    generics: Vec<String>,
    found: Vec<Found>,
}

impl Functions {
    fn in_module(&mut self, items: &[Item], shown: Shown) {
        let crate_root = self.crate_root && self.modules.is_empty();
        self.modules.push(Module::of(items, shown, crate_root));
        for item in items {
            self.visit_item(item);
        }
        self.modules.pop();
    }

    /// Reads the functions of the type or the trait at `owner`, unless code outside the file can not name it.
    fn in_type(&mut self, owner: Option<Vec<String>>, generics: &Generics, walk: impl FnOnce(&mut Self)) {
        if owner.as_ref().is_none_or(|path| shows_type(&self.modules, path)) {
            self.owner = owner.and_then(|mut path| path.pop());
            self.generics = generic_names(generics).collect();
            walk(self);
            self.owner = None;
            self.generics.clear();
        }
    }

    fn signature(&mut self, sig: &Signature) {
        let generics = self.generics.iter().cloned().chain(generic_names(&sig.generics)).collect();
        let mut types = Types { modules: &self.modules, generics, font: None };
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
            self.in_type(type_path(&block.self_ty), &block.generics, |walk| visit::visit_item_impl(walk, block));
        }
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        if is_public(&item.vis) {
            self.in_type(Some(vec![item.ident.to_string()]), &item.generics, |walk| visit::visit_item_trait(walk, item));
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
    /// The generic parameters that the signature sees. Each hides an import of its name.
    generics: Vec<String>,
    font: Option<&'static str>,
}

impl<'ast> Visit<'ast> for Types<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let start = path.leading_colon.iter().map(|_| ABSOLUTE.to_owned());
        let names: Vec<String> = start.chain(path.segments.iter().map(|segment| segment.ident.to_string())).collect();
        if !self.generics.contains(&names[0]) {
            self.font = self.font.or_else(|| font_crate(self.modules, &names));
        }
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
            let found = check(&syn::parse_file(&src).unwrap(), Path::new(file), file.ends_with("src/lib.rs"));
            assert!(found.is_empty(), "{file}: {found:?}");
        }
    }
}
