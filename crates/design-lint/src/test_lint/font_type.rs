//! `api/font-type`: a public function whose signature names a type of a font crate.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{GenericParam, Generics, ImplItemFn, Item, ItemImpl, ItemMod, ItemTrait, ItemUse, Signature, TraitItemFn, Type, Visibility};

use super::{FONT_TYPE, finding, for_tests};
use crate::report::Finding;
use crate::rules::flatten_use;
use crate::time_bounds::item_attrs;

/// The crates whose types differ from one version to the next. `craft_skrifa` is the copy of skrifa in `vendor`.
const FONT_CRATES: [&str; 7] = ["skrifa", "craft_skrifa", "harfrust", "read_fonts", "write_fonts", "font_types", "fontique"];

/// The public functions that take or return such a type on purpose, by file. A method has its type in front, and what is in
/// an inline module has the path of the module in front, as in `tables::Name::read`.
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
    let tree = Tree::of(&tree.items, crate_root);
    let mut functions = Functions { tree: &tree, at: 0, owner: None, generics: Vec::new(), found: Vec::new() };
    for (at, module) in tree.modules.iter().enumerate() {
        functions.at = at;
        module.items.iter().for_each(|item| functions.visit_item(item));
    }
    let mut found = functions.found;
    found.sort_by_key(|found| found.span.start());
    let allowed = allowed(path);
    let gone = allowed.iter().filter(|listed| !found.iter().any(|found| found.name == **listed)).map(|listed| {
        let message = format!("`{listed}` is no public function with a type of a font crate; take it off the list in `test_lint/font_type.rs`");
        Finding::new(FONT_TYPE, 1, 1, 1, message)
    });
    let new = found.iter().filter(|found| !allowed.contains(&found.name.as_str())).map(|found| {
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
    /// The name of the function behind its type and its modules, as [`ALLOWED`] writes it.
    name: String,
    span: proc_macro2::Span,
    /// The font crate.
    font: &'static str,
}

/// The first segment of a path that starts with `::`, so its next segment is a crate.
const ABSOLUTE: &str = "::";

/// What a path leads to through the modules and the imports of the file.
enum End {
    /// The module at this place in [`Tree::modules`].
    Module(usize),
    /// A name in the module at this place. The file need not define it.
    Item(usize, String),
    /// A path that starts at a crate, or at a name that the file does not explain.
    Outside(Vec<String>),
}

/// A module of the file: what it brings in and defines outside test code.
#[derive(Default)]
struct Module<'a> {
    items: &'a [Item],
    /// The names of the modules from the top of the file to this one.
    path: Vec<String>,
    /// The module around it; `None` for the file itself.
    parent: Option<usize>,
    public: bool,
    /// The paths behind each name that a `use` item brings in: more than one when each is for another system.
    imports: HashMap<String, Vec<Vec<String>>>,
    /// The names that `pub use` items give, and the path of each.
    reexports: Vec<(String, Vec<String>)>,
    /// The paths of the `use` items that end in `*`, and whether each is `pub`.
    globs: Vec<(bool, Vec<String>)>,
    /// The modules of this file that [`Self::globs`] lead to.
    brought: Vec<(bool, usize)>,
    /// The modules in this one by name. A module in another file has no place.
    children: HashMap<String, Vec<usize>>,
    /// The functions, types and traits.
    defined: HashSet<String>,
    /// The names that are `pub`, those of modules and `use` items too.
    shown: HashSet<String>,
}

impl Module<'_> {
    fn import(&mut self, import: &ItemUse) {
        let mut names = Vec::new();
        let mut start: Vec<String> = import.leading_colon.iter().map(|_| ABSOLUTE.to_owned()).collect();
        flatten_use(&mut start, &import.tree, &mut names);
        let public = is_public(&import.vis);
        for (name, path) in names {
            let Some(name) = name else {
                self.globs.push((public, path));
                continue;
            };
            if public {
                self.shown.insert(name.clone());
                self.reexports.push((name.clone(), path.clone()));
            }
            self.imports.entry(name).or_default().push(path);
        }
    }

    /// Whether code in the module can use `name`, without the globs.
    fn has(&self, name: &str) -> bool {
        self.defined.contains(name) || self.imports.contains_key(name) || self.children.contains_key(name)
    }

    /// The names that win over those of a glob. A module covers another module alone, not a function of its name.
    fn covers(&self) -> impl Iterator<Item = String> {
        let modules = self.children.keys().map(|name| format!("mod {name}"));
        self.defined.iter().chain(self.imports.keys()).cloned().chain(modules)
    }

    /// Whether `name` is a type of the module that is not `pub`.
    fn hides(&self, name: &str) -> bool {
        self.defined.contains(name) && !self.shown.contains(name)
    }
}

/// The names that a glob does not bring in, because the module with the glob has others of these names.
type Covered = BTreeSet<String>;

/// The modules of a file and what code outside the file can name of them.
struct Tree<'a> {
    /// Whether the file is the root of its crate.
    crate_root: bool,
    /// The file itself first, and each module before those in it.
    modules: Vec<Module<'a>>,
    /// The modules whose public items have a name outside the file, apart from the names that are covered.
    open: HashSet<(usize, Covered)>,
    /// The names in other modules that a `pub use` takes out of them.
    named: HashSet<(usize, String)>,
}

impl<'a> Tree<'a> {
    fn of(items: &'a [Item], crate_root: bool) -> Self {
        let mut tree = Self { crate_root, modules: Vec::new(), open: HashSet::new(), named: HashSet::new() };
        tree.add(items, Module { public: true, ..Module::default() });
        tree.follow_globs();
        tree.open_modules();
        tree
    }

    /// Adds `module` with `items` and the modules in it.
    fn add(&mut self, items: &'a [Item], module: Module<'a>) -> usize {
        let at = self.modules.len();
        let path = module.path.clone();
        self.modules.push(Module { items, ..module });
        for item in items.iter().filter(|item| !for_tests(item_attrs(item))) {
            let (vis, name) = match item {
                Item::Use(import) => {
                    self.modules[at].import(import);
                    continue;
                }
                Item::Mod(child) => {
                    let name = child.ident.to_string();
                    let inside = child.content.as_ref().map(|(_, items)| {
                        let path = [path.as_slice(), std::slice::from_ref(&name)].concat();
                        self.add(items, Module { path, parent: Some(at), public: is_public(&child.vis), ..Module::default() })
                    });
                    self.modules[at].children.entry(name.clone()).or_default().extend(inside);
                    if is_public(&child.vis) {
                        self.modules[at].shown.insert(name);
                    }
                    continue;
                }
                Item::Fn(item) => (&item.vis, &item.sig.ident),
                Item::Struct(item) => (&item.vis, &item.ident),
                Item::Enum(item) => (&item.vis, &item.ident),
                Item::Union(item) => (&item.vis, &item.ident),
                Item::Trait(item) => (&item.vis, &item.ident),
                _ => continue,
            };
            let module = &mut self.modules[at];
            module.defined.insert(name.to_string());
            if is_public(vis) {
                module.shown.insert(name.to_string());
            }
        }
        at
    }

    /// Fills [`Module::brought`]. A glob can lead through a module that another glob brings in, so each round uses what the
    /// one before it found.
    fn follow_globs(&mut self) {
        for _ in 0..=self.modules.len() {
            let modules_at = |at: usize, (public, path): &(bool, Vec<String>)| {
                let ends = self.ends(at, path).into_iter();
                ends.filter_map(|end| if let End::Module(from) = end { Some((*public, from)) } else { None }).collect::<Vec<_>>()
            };
            let found = self.modules.iter().enumerate().map(|(at, module)| module.globs.iter().flat_map(|glob| modules_at(at, glob)).collect());
            let found: Vec<Vec<(bool, usize)>> = found.collect();
            if self.modules.iter().zip(&found).all(|(module, found)| module.brought == *found) {
                return;
            }
            for (module, found) in self.modules.iter_mut().zip(found) {
                module.brought = found;
            }
        }
    }

    /// Fills [`Self::open`] and [`Self::named`], from the file itself through its public modules and `pub use` items.
    fn open_modules(&mut self) {
        let (mut open, mut named, mut next) = (HashSet::new(), HashSet::new(), vec![(0, Covered::new())]);
        while let Some((at, covered)) = next.pop() {
            if !open.insert((at, covered.clone())) {
                continue;
            }
            let module = &self.modules[at];
            for (name, children) in module.children.iter().filter(|(name, _)| !covered.contains(&format!("mod {name}"))) {
                let public = children.iter().filter(|child| self.modules[**child].public && !covered.contains(name));
                next.extend(public.map(|child| (*child, Covered::new())));
            }
            let around: Covered = covered.iter().cloned().chain(module.covers()).collect();
            next.extend(module.brought.iter().filter(|(public, _)| *public).map(|(_, from)| (*from, around.clone())));
            for (_, path) in module.reexports.iter().filter(|(name, _)| !covered.contains(name)) {
                let (mut passed, mut ends) = (HashSet::new(), Vec::new());
                self.follow(at, path, &mut passed, &mut ends);
                // A name that the path passes is public too, and the file need not show what is behind it.
                named.extend(passed);
                for end in ends {
                    match end {
                        End::Module(from) => next.push((from, Covered::new())),
                        End::Item(home, name) => drop(named.insert((home, name))),
                        End::Outside(_) => {}
                    }
                }
            }
        }
        (self.open, self.named) = (open, named);
    }

    /// What `path` leads to from the module at `at`. There is more than one end when a name has an import for each system,
    /// and none when the path leaves the file through `super`, `crate` or a module in another file.
    fn ends(&self, at: usize, path: &[String]) -> Vec<End> {
        let mut out = Vec::new();
        self.follow(at, path, &mut HashSet::new(), &mut out);
        out
    }

    /// Adds the [`Self::ends`] of `path` to `out`. `seen` has the names that were followed in each module, so names that lead
    /// to each other end.
    fn follow(&self, at: usize, path: &[String], seen: &mut HashSet<(usize, String)>, out: &mut Vec<End>) {
        let module = &self.modules[at];
        let Some((first, rest)) = path.split_first() else { return out.push(End::Module(at)) };
        let start = match first.as_str() {
            ABSOLUTE => return out.push(End::Outside(rest.to_vec())),
            "self" => Some(at),
            "super" => module.parent,
            "crate" => self.crate_root.then_some(0),
            _ => return self.follow_name(at, (first, rest), seen, out),
        };
        if let Some(start) = start {
            self.follow(start, rest, seen, out);
        }
    }

    /// [`Self::follow`] of a path that starts with the name `first`.
    fn follow_name(&self, at: usize, (first, rest): (&String, &[String]), seen: &mut HashSet<(usize, String)>, out: &mut Vec<End>) {
        let module = &self.modules[at];
        // A function that is defined or imported can have the name of a module, so each of them is followed.
        let imported = module.imports.get(first).filter(|_| seen.insert((at, first.clone())));
        for path in imported.into_iter().flatten() {
            self.follow(at, &[path.as_slice(), rest].concat(), seen, out);
        }
        let children = module.children.get(first);
        children.into_iter().flatten().for_each(|child| self.follow(*child, rest, seen, out));
        let (led, defined) = (imported.is_some() || children.is_some(), module.defined.contains(first));
        if led && !(defined && rest.is_empty()) {
            return;
        }
        let path = [std::slice::from_ref(first), rest].concat();
        if !defined {
            let brought = module.brought.iter().map(|(_, from)| *from);
            let brought: Vec<usize> = brought.filter(|from| self.brings(*from, at, first, &mut HashSet::new())).collect();
            if !brought.is_empty() {
                if seen.insert((at, format!("{first}::*"))) {
                    brought.into_iter().for_each(|from| self.follow(from, &path, seen, out));
                }
                return;
            }
        }
        out.push(if rest.is_empty() { End::Item(at, first.clone()) } else { End::Outside(path) });
    }

    /// Whether a glob of the module `from` brings `name` into the module `into`. A module in `from` also sees what is not
    /// `pub`. `seen` has the modules that were asked.
    fn brings(&self, from: usize, into: usize, name: &str, seen: &mut HashSet<usize>) -> bool {
        let inside = std::iter::successors(Some(into), |at| self.modules[*at].parent).any(|at| at == from);
        let module = &self.modules[from];
        if module.shown.contains(name) || inside && module.has(name) {
            return true;
        }
        seen.insert(from) && module.brought.iter().any(|(public, next)| (*public || inside) && self.brings(*next, from, name, seen))
    }

    /// Whether code outside the file can name the public item `name` of the module at `at`.
    fn shows(&self, at: usize, name: &str) -> bool {
        self.open.iter().any(|(open, covered)| *open == at && !covered.contains(name)) || self.named.contains(&(at, name.to_owned()))
    }

    /// The modules and the name of the type or trait that `path` names in the module at `at`, or `None` when code outside the
    /// file can not name it. Where the path leaves the file, the last name of `path` decides.
    fn shown_type(&self, at: usize, path: &[String]) -> Option<Vec<String>> {
        let ends = self.ends(at, path);
        let of_file = ends.iter().find_map(|end| match end {
            End::Item(home, name) if self.shows(*home, name) && !self.modules[*home].hides(name) => Some((*home, std::slice::from_ref(name))),
            _ => None,
        });
        let leaves = ends.is_empty() || ends.iter().any(|end| !matches!(end, End::Item(..)));
        let (home, name) = of_file.or_else(|| (leaves && self.shows(at, path.last()?)).then_some((at, path)))?;
        Some([self.modules[home].path.as_slice(), name].concat())
    }

    /// The font crate that `path` leads to from the module at `at`.
    fn font_crate(&self, at: usize, path: &[String]) -> Option<&'static str> {
        self.ends(at, path).iter().find_map(|end| {
            let End::Outside(path) = end else { return None };
            FONT_CRATES.into_iter().find(|font| path.first().is_some_and(|name| name == font))
        })
    }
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

/// Looks for the public functions of a module.
struct Functions<'a> {
    tree: &'a Tree<'a>,
    /// The place of the module in [`Tree::modules`].
    at: usize,
    /// The modules and the name of the type or the trait whose functions are read.
    owner: Option<Vec<String>>,
    /// The generic parameters of the `impl` or the trait whose functions are read.
    generics: Vec<String>,
    found: Vec<Found>,
}

impl Functions<'_> {
    /// Reads the functions of the type or the trait at `owner`, unless code outside the file can not name it. A type without a
    /// path has no owner.
    fn in_type(&mut self, owner: Option<&[String]>, generics: &Generics, walk: impl FnOnce(&mut Self)) {
        let shown = owner.map(|path| self.tree.shown_type(self.at, path));
        if !matches!(shown, Some(None)) {
            self.owner = shown.flatten();
            self.generics = generic_names(generics).collect();
            walk(self);
            self.owner = None;
            self.generics.clear();
        }
    }

    fn signature(&mut self, sig: &Signature) {
        let generics = self.generics.iter().cloned().chain(generic_names(&sig.generics)).collect();
        let mut types = Types { tree: self.tree, at: self.at, generics, font: None };
        types.visit_signature(sig);
        if let Some(font) = types.font {
            let around = self.owner.as_ref().unwrap_or(&self.tree.modules[self.at].path);
            let name = [around.as_slice(), &[sig.ident.to_string()]].concat().join("::");
            self.found.push(Found { name, span: sig.ident.span(), font });
        }
    }
}

impl<'ast> Visit<'ast> for Functions<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    // Each module of the tree is read on its own.
    fn visit_item_mod(&mut self, _: &'ast ItemMod) {}

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if is_public(&function.vis) && self.tree.shows(self.at, &function.sig.ident.to_string()) {
            self.signature(&function.sig);
        }
    }

    // The signatures of a trait's functions are the trait's, which may be one of the font crate.
    fn visit_item_impl(&mut self, block: &'ast ItemImpl) {
        if block.trait_.is_none() {
            self.in_type(type_path(&block.self_ty).as_deref(), &block.generics, |walk| visit::visit_item_impl(walk, block));
        }
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        if is_public(&item.vis) {
            self.in_type(Some(&[item.ident.to_string()]), &item.generics, |walk| visit::visit_item_trait(walk, item));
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
    tree: &'a Tree<'a>,
    /// The place of the module around the signature in [`Tree::modules`].
    at: usize,
    /// The generic parameters that the signature sees. Each hides an import of its name.
    generics: Vec<String>,
    font: Option<&'static str>,
}

impl<'ast> Visit<'ast> for Types<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let start = path.leading_colon.iter().map(|_| ABSOLUTE.to_owned());
        let names: Vec<String> = start.chain(path.segments.iter().map(|segment| segment.ident.to_string())).collect();
        if !self.generics.contains(&names[0]) {
            self.font = self.font.or_else(|| self.tree.font_crate(self.at, &names));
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
