//! `api/font-type`: a public function whose signature names a type of a font crate.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{
    Block, Fields, GenericParam, Generics, ImplItemFn, Item, ItemImpl, ItemMod, ItemStruct, ItemTrait, ItemUse, Signature, Stmt, TraitItemFn, Type,
    Visibility,
};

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
    let mut functions = Functions { tree: &tree, at: 0, blocks: Vec::new(), owner: Owner::default(), found: Vec::new() };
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
    /// A module in another file.
    File,
    /// A path that starts at a crate, or at a name that the file does not explain.
    Outside(Vec<String>),
}

/// Where code can name an item: everywhere for `None`, else in the module at this place in [`Tree::modules`] and in those
/// inside it. Of two such modules around one item, the inner one has the greater place.
type Reach = Option<usize>;

/// What a `use` item says about one name.
#[derive(Clone, PartialEq)]
struct Import {
    reach: Reach,
    path: Vec<String>,
    /// The spaces in which the path leads to something, which [`Tree::follow_imports`] finds.
    spaces: Vec<Space>,
}

/// A module of the file: what it brings in and defines outside test code.
#[derive(Default)]
struct Module<'a> {
    items: &'a [Item],
    /// The names of the modules from the top of the file to this one.
    path: Vec<String>,
    /// The module around it; `None` for the file itself.
    parent: Option<usize>,
    /// What `use` items bring in by name: more than one for a name when each is for another system.
    imports: HashMap<String, Vec<Import>>,
    /// The paths of the `use` items that end in `*`.
    globs: Vec<(Reach, Vec<String>)>,
    /// The modules of this file that [`Self::globs`] lead to.
    brought: Vec<(Reach, usize)>,
    /// The modules in this one by name. A module in another file has no place.
    children: HashMap<String, Vec<(Reach, Option<usize>)>>,
    /// The functions, constants, constructors, types and traits.
    defined: HashMap<Name, Vec<Reach>>,
}

/// A function and a type or a module can have one name.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Space {
    /// Functions, constants, and the constructors of structs without named fields.
    Value,
    /// Types, traits and modules.
    Type,
}

impl Space {
    const BOTH: [Self; 2] = [Self::Value, Self::Type];
}

type Name = (Space, String);

impl Module<'_> {
    fn import(&mut self, import: &ItemUse, reach: Reach) {
        let mut names = Vec::new();
        let mut start: Vec<String> = import.leading_colon.iter().map(|_| ABSOLUTE.to_owned()).collect();
        flatten_use(&mut start, &import.tree, &mut names);
        for (name, path) in names {
            match name {
                Some(name) => self.imports.entry(name).or_default().push(Import { reach, path, spaces: Vec::new() }),
                None => self.globs.push((reach, path)),
            }
        }
    }

    /// Where each item that the module itself has under `name` can be named.
    fn reaches(&self, name: &Name) -> impl Iterator<Item = Reach> {
        let (space, text) = name;
        let defined = self.defined.get(name).into_iter().flatten().copied();
        let children = self.children.get(text).filter(|_| *space == Space::Type).into_iter().flatten().map(|(reach, _)| *reach);
        let imports = self.imports.get(text).into_iter().flatten().filter(|import| import.spaces.contains(space)).map(|import| import.reach);
        defined.chain(children).chain(imports)
    }

    /// Whether the module itself has `name`, which then wins over the one of a glob.
    fn binds(&self, name: &Name) -> bool {
        self.reaches(name).next().is_some()
    }

    /// Whether the module itself has `name` and it is `pub`.
    fn is_shown(&self, name: &Name) -> bool {
        self.reaches(name).any(|reach| reach.is_none())
    }

    /// The names of the module itself that are `pub`, those of modules and `use` items too.
    fn shown(&self) -> impl Iterator<Item = Name> {
        let children = self.children.keys().map(|name| (Space::Type, name.clone()));
        let imports = self.imports.keys().flat_map(|name| Space::BOTH.map(|space| (space, name.clone())));
        self.defined.keys().cloned().chain(children).chain(imports).filter(|name| self.is_shown(name))
    }
}

/// The state while a path is followed.
#[derive(Default)]
struct Walk {
    /// The imports that lead to the current place, by module and name. Each is followed once on the way, so imports that lead
    /// to each other end.
    active: HashSet<(usize, String)>,
    /// The paths that were followed from each module.
    done: HashSet<(usize, Vec<String>)>,
    /// Every import that was followed.
    passed: HashSet<(usize, String)>,
    ends: Vec<End>,
}

/// The modules of a file and what code outside the file can name of them.
struct Tree<'a> {
    /// Whether the file is the root of its crate.
    crate_root: bool,
    /// The file itself first, and each module before those in it.
    modules: Vec<Module<'a>>,
    /// The modules whose public items code outside the file can name. A name that another one covers is not in `named`.
    open: HashSet<usize>,
    /// The names that a public path goes through or ends at without a definition in this file.
    passed: HashSet<(usize, String)>,
    /// The public names of the file that code outside it can name, by the module that defines each.
    named: HashSet<(usize, Name)>,
}

impl<'a> Tree<'a> {
    fn of(items: &'a [Item], crate_root: bool) -> Self {
        let mut tree = Self { crate_root, modules: Vec::new(), open: HashSet::new(), passed: HashSet::new(), named: HashSet::new() };
        tree.add(items, Module::default());
        tree.follow_imports();
        tree.open_modules();
        tree
    }

    /// The module at `at` and those around it, the innermost first.
    fn around(&self, at: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(at), |at| self.modules[*at].parent)
    }

    /// Where an item of the module at `at` with the visibility `vis` can be named. `pub(crate)` reaches the whole file, and so
    /// does `pub(in crate::…)` in a file that is not the root of its crate.
    fn reach(&self, at: usize, vis: &Visibility) -> Reach {
        let limit = match vis {
            Visibility::Public(_) => return None,
            Visibility::Inherited => return Some(at),
            Visibility::Restricted(limit) => limit,
        };
        let names: Vec<String> = limit.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        if let Some((first, path)) = names.split_first()
            && first == "crate"
        {
            return self.around(at).find(|around| self.crate_root && self.modules[*around].path == path).or(Some(0));
        }
        let levels = names.iter().filter(|name| *name == "super").count();
        self.around(at).nth(levels).or(Some(0))
    }

    /// Whether code in the module at `at` can name what has `reach`.
    fn sees(&self, at: usize, reach: Reach) -> bool {
        reach.is_none_or(|reach| self.around(at).any(|around| around == reach))
    }

    /// Where the constructor of `item` in the module at `at` can be named, which takes every field too. `None` when the struct
    /// has named fields and so no constructor.
    fn constructor(&self, at: usize, item: &ItemStruct) -> Option<Vec<Reach>> {
        let fields = item.fields.iter().map(|field| self.reach(at, &field.vis));
        let narrowest = fields.fold(self.reach(at, &item.vis), Reach::max);
        (!matches!(item.fields, Fields::Named(_))).then(|| vec![narrowest])
    }

    /// Adds `module` with `items` and the modules in it.
    fn add(&mut self, items: &'a [Item], module: Module<'a>) -> usize {
        let at = self.modules.len();
        let path = module.path.clone();
        self.modules.push(Module { items, ..module });
        for item in items.iter().filter(|item| !for_tests(item_attrs(item))) {
            let (vis, name) = match item {
                Item::Use(import) => {
                    let reach = self.reach(at, &import.vis);
                    self.modules[at].import(import, reach);
                    continue;
                }
                Item::Mod(child) => {
                    let name = child.ident.to_string();
                    let inside = child.content.as_ref().map(|(_, items)| {
                        let path = [path.as_slice(), std::slice::from_ref(&name)].concat();
                        self.add(items, Module { path, parent: Some(at), ..Module::default() })
                    });
                    let reach = self.reach(at, &child.vis);
                    self.modules[at].children.entry(name).or_default().push((reach, inside));
                    continue;
                }
                Item::Fn(item) => (&item.vis, (Space::Value, item.sig.ident.to_string())),
                Item::Const(item) => (&item.vis, (Space::Value, item.ident.to_string())),
                Item::Static(item) => (&item.vis, (Space::Value, item.ident.to_string())),
                Item::Struct(item) => {
                    let name = item.ident.to_string();
                    if let Some(constructor) = self.constructor(at, item) {
                        self.modules[at].defined.entry((Space::Value, name.clone())).or_default().extend(constructor);
                    }
                    (&item.vis, (Space::Type, name))
                }
                Item::Enum(item) => (&item.vis, (Space::Type, item.ident.to_string())),
                Item::Union(item) => (&item.vis, (Space::Type, item.ident.to_string())),
                Item::Trait(item) => (&item.vis, (Space::Type, item.ident.to_string())),
                _ => continue,
            };
            let reach = self.reach(at, vis);
            self.modules[at].defined.entry(name).or_default().push(reach);
        }
        at
    }

    /// Fills [`Module::brought`] and [`Import::spaces`]. An import can lead through another one or through a module that a glob
    /// brings in, so each round uses what the one before it found. In the first two, no import and then no glob is known.
    fn follow_imports(&mut self) {
        for _ in 0..self.modules.len() + 3 {
            let modules_at = |at: usize, (reach, path): &(Reach, Vec<String>)| {
                let ends = self.ends(at, path).into_iter();
                ends.filter_map(|end| if let End::Module(from) = end { Some((*reach, from)) } else { None }).collect::<Vec<_>>()
            };
            let found = self.modules.iter().enumerate().map(|(at, module)| {
                let brought: Vec<(Reach, usize)> = module.globs.iter().flat_map(|glob| modules_at(at, glob)).collect();
                let mut imports = module.imports.clone();
                imports.values_mut().flatten().for_each(|import| import.spaces = self.spaces(at, &import.path));
                (brought, imports)
            });
            let found: Vec<_> = found.collect();
            if self.modules.iter().zip(&found).all(|(module, (brought, imports))| module.brought == *brought && module.imports == *imports) {
                return;
            }
            for (module, (brought, imports)) in self.modules.iter_mut().zip(found) {
                (module.brought, module.imports) = (brought, imports);
            }
        }
    }

    /// The spaces in which a `use` item of the module at `at` finds something behind `path`: both where the file does not tell.
    fn spaces(&self, at: usize, path: &[String]) -> Vec<Space> {
        let ends = self.ends(at, path);
        let has = |end: &End, space: Space| match end {
            End::Module(_) | End::File => space == Space::Type,
            End::Item(home, name) => {
                let [value, ty] = Space::BOTH.map(|space| self.modules[*home].defined.get(&(space, name.clone())));
                let defined = if space == Space::Value { value } else { ty };
                value.or(ty).is_none() || defined.is_some_and(|reaches| reaches.iter().any(|reach| self.sees(at, *reach)))
            }
            End::Outside(_) => true,
        };
        Space::BOTH.into_iter().filter(|space| ends.is_empty() || ends.iter().any(|end| has(end, *space))).collect()
    }

    /// Fills [`Self::open`], [`Self::passed`] and [`Self::named`], from the file itself through its public modules and
    /// `pub use` items.
    fn open_modules(&mut self) {
        let (mut open, mut passed, mut named, mut done) = (HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new());
        // A public name of a module, or `None` for all of them.
        let mut next = vec![(0, None)];
        while let Some((at, name)) = next.pop() {
            if !done.insert((at, name.clone())) {
                continue;
            }
            let Some(name) = name else {
                let (modules, names) = self.exports(at);
                open.extend(modules);
                next.extend(names.into_iter().map(|name| (at, Some(name))));
                continue;
            };
            let module = &self.modules[at];
            if !module.is_shown(&name) {
                if !module.binds(&name) {
                    next.extend(module.brought.iter().filter(|(reach, _)| reach.is_none()).map(|(_, from)| (*from, Some(name.clone()))));
                }
                continue;
            }
            let (space, text) = &name;
            if *space == Space::Type {
                let children = module.children.get(text).into_iter().flatten().filter(|(reach, _)| reach.is_none());
                next.extend(children.filter_map(|(_, child)| Some(((*child)?, None))));
            }
            let imports = module.imports.get(text).into_iter().flatten();
            for import in imports.filter(|import| import.reach.is_none() && import.spaces.contains(space)) {
                let mut walk = Walk::default();
                self.follow(at, &import.path, &mut walk);
                passed.extend(walk.passed);
                for end in walk.ends {
                    match end {
                        End::Module(from) => next.push((from, None)),
                        End::Item(home, text) => {
                            let found = (*space, text.clone());
                            if self.modules[home].is_shown(&found) {
                                named.insert((home, found));
                            }
                            passed.insert((home, text));
                        }
                        End::File | End::Outside(_) => {}
                    }
                }
            }
            if module.defined.contains_key(&name) {
                named.insert((at, name));
            }
        }
        (self.open, self.passed, self.named) = (open, passed, named);
    }

    /// The module at `at` and those that its public globs lead to, and the public names of all of them.
    fn exports(&self, at: usize) -> (HashSet<usize>, HashSet<Name>) {
        let (mut modules, mut names, mut next) = (HashSet::new(), HashSet::new(), vec![at]);
        while let Some(at) = next.pop() {
            if modules.insert(at) {
                names.extend(self.modules[at].shown());
                next.extend(self.modules[at].brought.iter().filter(|(reach, _)| reach.is_none()).map(|(_, from)| *from));
            }
        }
        (modules, names)
    }

    /// What `path` leads to from the module at `at`. There is more than one end when a name has an import for each system,
    /// and none when the path leaves the file through `super`, `crate` or the names of a module in another file.
    fn ends(&self, at: usize, path: &[String]) -> Vec<End> {
        let mut walk = Walk::default();
        self.follow(at, path, &mut walk);
        walk.ends
    }

    /// Adds the [`Self::ends`] of `path` to `walk`.
    fn follow(&self, at: usize, path: &[String], walk: &mut Walk) {
        let Some((first, rest)) = path.split_first() else { return walk.ends.push(End::Module(at)) };
        let start = match first.as_str() {
            ABSOLUTE => return walk.ends.push(End::Outside(rest.to_vec())),
            "self" => Some(at),
            "super" => self.modules[at].parent,
            "crate" => self.crate_root.then_some(0),
            _ => return self.follow_name(at, (first, rest), walk),
        };
        if let Some(start) = start {
            self.follow(start, rest, walk);
        }
    }

    /// [`Self::follow`] of a path that starts with the name `first`.
    fn follow_name(&self, at: usize, (first, rest): (&String, &[String]), walk: &mut Walk) {
        let module = &self.modules[at];
        let (key, path) = ((at, first.clone()), [std::slice::from_ref(first), rest].concat());
        // Only a module or a type has names of its own.
        let spaces = if rest.is_empty() { &Space::BOTH[..] } else { &[Space::Type] };
        // A function that is defined or imported can have the name of a module, so each of them is followed.
        let imports = module.imports.get(first).filter(|_| !walk.active.contains(&key)).into_iter().flatten();
        let imports: Vec<&Import> = imports.filter(|import| import.spaces.iter().any(|space| spaces.contains(space))).collect();
        if !imports.is_empty() && walk.done.insert((at, path.clone())) {
            walk.passed.insert(key.clone());
            walk.active.insert(key.clone());
            imports.iter().for_each(|import| self.follow(at, &[import.path.as_slice(), rest].concat(), walk));
            walk.active.remove(&key);
        }
        let children = module.children.get(first);
        for (_, child) in children.into_iter().flatten() {
            match child {
                Some(child) => self.follow(*child, rest, walk),
                None if rest.is_empty() => walk.ends.push(End::File),
                None => {}
            }
        }
        let names: Vec<Name> = spaces.iter().map(|space| (*space, first.clone())).collect();
        let brings = |from: &usize| names.iter().any(|name| !module.binds(name) && self.brings(*from, at, name, &mut HashSet::new()));
        let brought: Vec<usize> = module.brought.iter().map(|(_, from)| *from).filter(brings).collect();
        let led = !imports.is_empty() || children.is_some() || !brought.is_empty();
        let by_glob = [path.as_slice(), &["*".to_owned()]].concat();
        if !brought.is_empty() && walk.done.insert((at, by_glob)) {
            brought.into_iter().for_each(|from| self.follow(from, &path, walk));
        }
        if rest.is_empty() && (!led || names.iter().any(|name| module.defined.contains_key(name))) {
            walk.ends.push(End::Item(at, first.clone()));
        } else if !led {
            walk.ends.push(End::Outside(path));
        }
    }

    /// Whether a glob of the module `from` brings `name` into the module `into`, which has to see the name and each glob on the
    /// way to it. `seen` has the pairs of modules that were asked.
    fn brings(&self, from: usize, into: usize, name: &Name, seen: &mut HashSet<(usize, usize)>) -> bool {
        let module = &self.modules[from];
        if module.binds(name) {
            return module.reaches(name).any(|reach| self.sees(into, reach));
        }
        if !seen.insert((from, into)) {
            return false;
        }
        // What both modules see is what the innermost module around the two sees.
        let both = self.around(from).find(|around| self.sees(into, Some(*around))).unwrap_or(0);
        module.brought.iter().any(|(reach, next)| self.sees(into, *reach) && self.brings(*next, both, name, seen))
    }

    /// Whether code outside the file can name the public item `name` of the module at `at`. An item that the module does not
    /// define itself, such as a type of another file, is as public as the module.
    fn shows(&self, at: usize, space: Space, name: &str) -> bool {
        let name = (space, name.to_owned());
        let elsewhere = !self.modules[at].defined.contains_key(&name) && (self.open.contains(&at) || self.passed.contains(&(at, name.1.clone())));
        elsewhere || self.named.contains(&(at, name))
    }

    /// The modules and the name of the type or trait that `path` names in the module at `at`, or `None` when code outside the
    /// file can not name it. Where the path leaves the file, the last name of `path` decides.
    fn shown_type(&self, at: usize, path: &[String]) -> Option<Vec<String>> {
        let ends = self.ends(at, path);
        let of_file = ends.iter().find_map(|end| match end {
            End::Item(home, name) if self.shows(*home, Space::Type, name) => Some((*home, std::slice::from_ref(name))),
            _ => None,
        });
        let leaves = ends.is_empty() || ends.iter().any(|end| !matches!(end, End::Item(..)));
        let (home, name) = of_file.or_else(|| (leaves && self.shows(at, Space::Type, path.last()?)).then_some((at, path)))?;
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

/// The name of the type, the trait or the module that `statement` declares.
fn declared_type(statement: &Stmt) -> Option<String> {
    let Stmt::Item(item) = statement else { return None };
    let name = match item {
        Item::Struct(item) => &item.ident,
        Item::Enum(item) => &item.ident,
        Item::Union(item) => &item.ident,
        Item::Trait(item) => &item.ident,
        Item::Type(item) => &item.ident,
        Item::Mod(item) => &item.ident,
        _ => return None,
    };
    (!for_tests(item_attrs(item))).then(|| name.to_string())
}

/// Looks for the public functions of a module.
struct Functions<'a> {
    tree: &'a Tree<'a>,
    /// The place of the module in [`Tree::modules`].
    at: usize,
    /// The types, traits and modules that each block around the code declares. Each hides one of its name in the module, and
    /// code outside the block can not name it.
    blocks: Vec<Vec<String>>,
    owner: Owner,
    found: Vec<Found>,
}

/// The `impl` or the trait whose functions are read.
#[derive(Default)]
struct Owner {
    /// The modules and the name of the type or the trait; `None` for a type without a path.
    path: Option<Vec<String>>,
    /// The signatures count as no public ones: code outside the file can not name the type, or they are those of a trait.
    hidden: bool,
    generics: Vec<String>,
}

impl Functions<'_> {
    /// Reads the functions of the type or the trait at `path`. An `impl` in one of them has an owner of its own.
    fn in_type(&mut self, path: Option<&[String]>, hidden: bool, generics: &Generics, walk: impl FnOnce(&mut Self)) {
        let in_block = path.and_then(<[String]>::first).is_some_and(|first| self.blocks.iter().flatten().any(|name| name == first));
        let shown = path.map(|path| self.tree.shown_type(self.at, path));
        let hidden = hidden || in_block || matches!(shown, Some(None));
        let owner = Owner { path: shown.flatten(), hidden, generics: generic_names(generics).collect() };
        let around = std::mem::replace(&mut self.owner, owner);
        walk(self);
        self.owner = around;
    }

    fn signature(&mut self, sig: &Signature) {
        let hiding = self.blocks.iter().flatten().chain(&self.owner.generics).cloned().chain(generic_names(&sig.generics)).collect();
        let mut types = Types { tree: self.tree, at: self.at, hiding, font: None };
        types.visit_signature(sig);
        if let Some(font) = types.font {
            let around = self.owner.path.as_ref().unwrap_or(&self.tree.modules[self.at].path);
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

    fn visit_block(&mut self, block: &'ast Block) {
        self.blocks.push(block.stmts.iter().filter_map(declared_type).collect());
        visit::visit_block(self, block);
        self.blocks.pop();
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if self.blocks.is_empty() && is_public(&function.vis) && self.tree.shows(self.at, Space::Value, &function.sig.ident.to_string()) {
            self.signature(&function.sig);
        }
        self.visit_block(&function.block);
    }

    // The signatures of a trait's functions are the trait's, which may be one of the font crate.
    fn visit_item_impl(&mut self, block: &'ast ItemImpl) {
        let path = type_path(&block.self_ty);
        self.in_type(path.as_deref(), block.trait_.is_some(), &block.generics, |walk| visit::visit_item_impl(walk, block));
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        let path = [item.ident.to_string()];
        self.in_type(Some(&path), !is_public(&item.vis), &item.generics, |walk| visit::visit_item_trait(walk, item));
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        if for_tests(&method.attrs) {
            return;
        }
        if is_public(&method.vis) && !self.owner.hidden {
            self.signature(&method.sig);
        }
        self.visit_block(&method.block);
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        if for_tests(&method.attrs) {
            return;
        }
        if !self.owner.hidden {
            self.signature(&method.sig);
        }
        method.default.iter().for_each(|block| self.visit_block(block));
    }
}

/// Looks for a type or a trait of a font crate in a signature.
struct Types<'a> {
    tree: &'a Tree<'a>,
    /// The place of the module around the signature in [`Tree::modules`].
    at: usize,
    /// The generic parameters that the signature sees and the types of the blocks around it. Each hides an import of its name.
    hiding: Vec<String>,
    font: Option<&'static str>,
}

impl<'ast> Visit<'ast> for Types<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let start = path.leading_colon.iter().map(|_| ABSOLUTE.to_owned());
        let names: Vec<String> = start.chain(path.segments.iter().map(|segment| segment.ident.to_string())).collect();
        if !self.hiding.contains(&names[0]) {
            self.font = self.font.or_else(|| self.tree.font_crate(self.at, &names));
        }
        visit::visit_path(self, path);
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    // The length of an array and a constant argument are numbers to the caller, whatever they are computed from.
    fn visit_expr(&mut self, _: &'ast syn::Expr) {}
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
