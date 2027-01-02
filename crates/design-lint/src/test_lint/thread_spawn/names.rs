//! What the names of a file stand for, through its imports and the modules written out in it.

use std::collections::HashMap;
use std::rc::Rc;
use std::slice::from_ref;

use proc_macro2::LineColumn;
use syn::{Attribute, Block, Fields, ForeignItem, GenericParam, Generics, Ident, Item, ItemStruct, ItemUse, Stmt, Visibility};

use super::for_tests;
use crate::rules::flatten_use;
use crate::time_bounds::item_attrs;

/// Rust keeps types and modules apart from values, so a constant does not hide a module of the same name.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Space {
    Types,
    Values,
}

impl Space {
    fn other(self) -> Self {
        match self {
            Self::Types => Self::Values,
            Self::Values => Self::Types,
        }
    }
}

enum Meaning {
    /// An import, with its path as written.
    Import(Vec<String>),
    /// A module written out in the file.
    Module(Rc<Frame>),
    /// An item, a type parameter, or a module in another file.
    Own,
}

struct Named {
    meaning: Meaning,
    /// Whether a `cfg` decides if the name is declared. Without it the name can stand for one from further out.
    conditional: bool,
    /// A glob import brings the name only where all of these reach.
    vis: Vec<Visibility>,
}

/// A glob import, with its path as written.
struct Glob {
    path: Vec<String>,
    conditional: bool,
    vis: Visibility,
}

/// Where the file starts. The name of a module never stands there.
const FILE_START: LineColumn = LineColumn { line: 1, column: 0 };

/// The names declared directly in a module, a block or a list of type parameters. A name with several meanings has them
/// under different `cfg`s.
#[derive(Default)]
pub(crate) struct Frame {
    names: HashMap<(Space, String), Vec<Named>>,
    globs: Vec<Glob>,
    /// Where the module's name stands, or [`FILE_START`] for the file itself. `None` for a block or type parameters: a
    /// module does not see the names of the module around it, and a block does.
    module: Option<LineColumn>,
}

/// A name without the `r#` of a raw identifier: `r#spawn` and `spawn` are the same name.
pub(crate) fn plain(name: &impl ToString) -> String {
    let name = name.to_string();
    name.strip_prefix("r#").map(str::to_owned).unwrap_or(name)
}

/// The segments of a path. The first one is empty when the path starts with `::`.
pub(crate) fn segments(path: &syn::Path) -> Vec<String> {
    let root = path.leading_colon.map(|_| String::new());
    root.into_iter().chain(path.segments.iter().map(|segment| plain(&segment.ident))).collect()
}

/// What a `use` item imports: each name with its path as written, or `None` and the path of a glob import.
pub(super) fn imports(item: &ItemUse) -> Vec<(Option<String>, Vec<String>)> {
    let mut found = Vec::new();
    let mut root: Vec<String> = item.leading_colon.iter().map(|_| String::new()).collect();
    flatten_use(&mut root, &item.tree, &mut found);
    found.into_iter().map(|(name, path)| (name.as_ref().map(plain), path.iter().map(plain).collect())).collect()
}

pub(crate) fn has_cfg(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

impl Frame {
    pub(crate) fn of_file(file: &syn::File, include_tests: bool) -> Self {
        Self::of(file.items.iter(), Some(FILE_START), include_tests)
    }

    pub(crate) fn of_module(module: &syn::ItemMod, include_tests: bool) -> Self {
        Self::of(module.content.iter().flat_map(|(_, items)| items), Some(module.ident.span().start()), include_tests)
    }

    pub(crate) fn of_block(block: &Block, include_tests: bool) -> Self {
        let items = block.stmts.iter().filter_map(|stmt| if let Stmt::Item(item) = stmt { Some(item) } else { None });
        Self::of(items, None, include_tests)
    }

    fn of<'i>(items: impl Iterator<Item = &'i Item>, module: Option<LineColumn>, include_tests: bool) -> Self {
        let mut frame = Self { module, ..Self::default() };
        items.filter(|item| include_tests || !for_tests(item_attrs(item))).for_each(|item| frame.add(item, include_tests));
        frame
    }

    pub(crate) fn of_generics(generics: &Generics, include_tests: bool) -> Self {
        let mut frame = Self::default();
        for param in &generics.params {
            let (attrs, name, space) = match param {
                GenericParam::Type(param) => (&param.attrs, &param.ident, Space::Types),
                GenericParam::Const(param) => (&param.attrs, &param.ident, Space::Values),
                GenericParam::Lifetime(_) => continue,
            };
            if include_tests || !for_tests(attrs) {
                frame.declare(name, space, has_cfg(attrs), &[]);
            }
        }
        frame
    }

    fn add(&mut self, item: &Item, include_tests: bool) {
        let conditional = has_cfg(item_attrs(item));
        let (name, space, vis) = match item {
            Item::Fn(i) => (&i.sig.ident, Space::Values, &i.vis),
            Item::Const(i) => (&i.ident, Space::Values, &i.vis),
            Item::Static(i) => (&i.ident, Space::Values, &i.vis),
            Item::Struct(i) => return self.add_struct(i, conditional),
            Item::Enum(i) => (&i.ident, Space::Types, &i.vis),
            Item::Union(i) => (&i.ident, Space::Types, &i.vis),
            Item::Trait(i) => (&i.ident, Space::Types, &i.vis),
            Item::TraitAlias(i) => (&i.ident, Space::Types, &i.vis),
            Item::Type(i) => (&i.ident, Space::Types, &i.vis),
            _ => return self.add_names(item, conditional, include_tests),
        };
        self.declare(name, space, conditional, from_ref(vis));
    }

    /// Adds the type and, for `struct Job;` and `struct Job(u8);`, the value of that name. The value of the second form
    /// reaches as far as each of the fields.
    fn add_struct(&mut self, item: &ItemStruct, conditional: bool) {
        self.declare(&item.ident, Space::Types, conditional, from_ref(&item.vis));
        if !matches!(item.fields, Fields::Named(_)) {
            let vis: Vec<_> = std::iter::once(&item.vis).chain(item.fields.iter().map(|field| &field.vis)).cloned().collect();
            self.declare(&item.ident, Space::Values, conditional, &vis);
        }
    }

    /// Adds the names of a module, an import or an `extern` block.
    fn add_names(&mut self, item: &Item, conditional: bool, include_tests: bool) {
        match item {
            Item::Mod(i) => {
                let meaning = if i.content.is_some() { Meaning::Module(Rc::new(Self::of_module(i, include_tests))) } else { Meaning::Own };
                self.insert(Space::Types, plain(&i.ident), Named { meaning, conditional, vis: vec![i.vis.clone()] });
            }
            Item::ExternCrate(i) => {
                let name = i.rename.as_ref().map_or(&i.ident, |(_, name)| name);
                let path = if i.ident == "self" { vec!["crate".to_owned()] } else { vec![String::new(), plain(&i.ident)] };
                self.import(&plain(name), &path, conditional, &i.vis);
            }
            Item::ForeignMod(i) => {
                for item in &i.items {
                    let (attrs, name, space, vis) = match item {
                        ForeignItem::Fn(i) => (&i.attrs, &i.sig.ident, Space::Values, &i.vis),
                        ForeignItem::Static(i) => (&i.attrs, &i.ident, Space::Values, &i.vis),
                        ForeignItem::Type(i) => (&i.attrs, &i.ident, Space::Types, &i.vis),
                        _ => continue,
                    };
                    if include_tests || !for_tests(attrs) {
                        self.declare(name, space, conditional || has_cfg(attrs), from_ref(vis));
                    }
                }
            }
            Item::Use(i) => {
                for (local, path) in imports(i) {
                    match local {
                        Some(local) => self.import(&local, &path, conditional, &i.vis),
                        None => self.globs.push(Glob { path, conditional, vis: i.vis.clone() }),
                    }
                }
            }
            _ => {}
        }
    }

    fn declare(&mut self, name: &Ident, space: Space, conditional: bool, vis: &[Visibility]) {
        self.insert(space, plain(name), Named { meaning: Meaning::Own, conditional, vis: vis.to_vec() });
    }

    /// Adds an import to both spaces. [`Search::occupies`] tells later which of them it declares the name in.
    fn import(&mut self, name: &str, path: &[String], conditional: bool, vis: &Visibility) {
        for space in [Space::Types, Space::Values] {
            self.insert(space, name.to_owned(), Named { meaning: Meaning::Import(path.to_vec()), conditional, vis: vec![vis.clone()] });
        }
    }

    fn insert(&mut self, space: Space, name: String, named: Named) {
        self.names.entry((space, name)).or_default().push(named);
    }

    /// Whether both are the same module, block or list of type parameters. A module can be read more than once.
    fn is(self: &Rc<Self>, other: &Rc<Self>) -> bool {
        Rc::ptr_eq(self, other) || self.module.is_some() && self.module == other.module
    }
}

/// Whether `path`, written where the innermost of `frames` stands, can name the item `name` of `std::thread`. The first
/// frame is the file. `crate_root` tells whether `crate::` names the items of that file. A path of more than [`MAX_STEPS`]
/// imports counts as naming it. A local of that name hides the first `hidden` frames and everything outside the file; 0
/// means that there is none.
pub(super) fn is_thread_item(frames: &[Rc<Frame>], hidden: usize, crate_root: bool, path: &[String], space: Space, name: &str) -> bool {
    let mut search = Search::new(crate_root);
    let places = if hidden == 0 { search.resolve(frames, path, space) } else { search.lexical(frames, hidden, path, space) }.places;
    search.too_deep || places.iter().any(|place| matches!(place, Place::Outside(path) if *path == ["std", "thread", name]))
}

/// Whether all meanings of `path` in this file name the given standard-library thread item.
/// An exemption requires certainty, including when a `cfg` can change what the name means.
pub(crate) fn resolves_to_thread_item(frames: &[Rc<Frame>], hidden: usize, path: &[String], space: Space, name: &str) -> bool {
    let mut search = Search::new(false);
    let found = if hidden == 0 { search.resolve(frames, path, space) } else { search.lexical(frames, hidden, path, space) };
    !search.too_deep
        && (hidden == 0 || found.settled)
        && !found.places.is_empty()
        && found.places.iter().all(|place| matches!(place, Place::Outside(path) if *path == ["std", "thread", name]))
}

/// Whether each module that `path` can name, written where the innermost of `frames` stands, is outside the file at a path
/// that `matches`.
pub(super) fn leads_outside(frames: &[Rc<Frame>], crate_root: bool, path: &[String], matches: impl Fn(&[String]) -> bool) -> bool {
    let mut search = Search::new(crate_root);
    let places = search.resolve(frames, path, Space::Types).places;
    !search.too_deep && !places.is_empty() && places.iter().all(|place| matches!(place, Place::Outside(path) if matches(path)))
}

/// Whether an item or an import hides a local called `name` that was bound inside the first `outer` of `frames`.
pub(crate) fn hides_local(frames: &[Rc<Frame>], outer: usize, crate_root: bool, name: &str) -> bool {
    Search::new(crate_root).lexical(frames, outer, &[name.to_owned()], Space::Values).settled
}

/// Where a path leads.
#[derive(Clone)]
enum Place {
    /// A path that starts at another crate, or at a name that the file does not declare.
    Outside(Vec<String>),
    /// A module of the file, with the modules and blocks around it.
    Module(Vec<Rc<Frame>>),
    /// An item, or something in another file. The names inside it are unknown.
    Unseen,
}

impl Place {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Outside(path), Self::Outside(other)) => path == other,
            (Self::Module(frames), Self::Module(other)) => frames.last().zip(other.last()).is_some_and(|(frame, other)| frame.is(other)),
            (Self::Unseen, Self::Unseen) => true,
            _ => false,
        }
    }
}

/// What a path names.
#[derive(Clone, Default)]
struct Found {
    /// Each place once.
    places: Vec<Place>,
    /// Whether the path names something under some `cfg`, or can do so in another file or crate.
    declared: bool,
    /// Whether an item or an import declares the first name under every `cfg`, so it hides those from further out.
    settled: bool,
}

impl Found {
    /// Adds another meaning of the same path, which does not change what is settled.
    fn add(&mut self, other: Self) {
        self.declared |= other.declared;
        for place in other.places {
            if !self.places.iter().any(|known| known.is(&place)) {
                self.places.push(place);
            }
        }
    }

    /// A path that starts at another crate, or at a name that the file does not declare.
    fn outside(path: Vec<String>, space: Space) -> Self {
        Self { declared: outside_declares(&path, space), places: vec![Place::Outside(path)], settled: false }
    }

    fn unseen() -> Self {
        Self { places: vec![Place::Unseen], declared: true, settled: false }
    }
}

/// How many names a search follows one inside another, which bounds its use of the stack.
const MAX_STEPS: usize = 256;

struct Search {
    crate_root: bool,
    /// The names being followed, with how many names came after each. An import that leads back to one of them with as many
    /// after it does not name itself: `use rayon;`.
    open: Vec<(*const Frame, Space, String, usize)>,
    /// Whether the search stopped at [`MAX_STEPS`].
    too_deep: bool,
    /// What the paths followed so far name. A chain of names with two meanings each takes one step for each name.
    known: HashMap<Followed, Found>,
}

/// A path followed from a frame, and the module that reads its first name through a glob import.
type Followed = (*const Frame, Space, Vec<String>, Option<LineColumn>);

impl Search {
    fn new(crate_root: bool) -> Self {
        Self { crate_root, open: Vec::new(), too_deep: false, known: HashMap::new() }
    }

    /// Where a path leads that is written in the last of `frames`. What it settles is left out.
    fn resolve(&mut self, frames: &[Rc<Frame>], path: &[String], space: Space) -> Found {
        match path.first().map(String::as_str) {
            None => return Found::default(),
            Some("") => return Found::outside(path[1..].to_vec(), space),
            Some("self" | "super" | "crate") => {
                return self.anchor(frames, path).map_or_else(Found::unseen, |(module, rest)| self.member(module, rest, space));
            }
            Some(_) => {}
        }
        let mut found = self.lexical(frames, 0, path, space);
        if !std::mem::take(&mut found.settled) {
            let mut outside = Found::outside(path.to_vec(), space);
            outside.declared &= found.declared || path.len() > 1 || !self.is_only_in(frames, path, space.other());
            found.add(outside);
        }
        found
    }

    /// Where the frames around the last of `frames` lead a path, up to the innermost module or to one that settles its first
    /// name. The first `hidden` frames are left out.
    fn lexical(&mut self, frames: &[Rc<Frame>], hidden: usize, path: &[String], space: Space) -> Found {
        let first = innermost_module(frames).unwrap_or(0).max(hidden);
        let mut found = Found::default();
        for end in (first + 1..=frames.len()).rev() {
            let inner = self.name(&frames[..end], path, space, None);
            found.settled = inner.settled;
            found.add(inner);
            if found.settled {
                break;
            }
        }
        found
    }

    /// Whether the file shows that a name it does not declare in the other space stands for something in `space`: a module
    /// is no value.
    fn is_only_in(&mut self, frames: &[Rc<Frame>], name: &[String], space: Space) -> bool {
        self.lexical(frames, 0, name, space).places.iter().any(|place| match place {
            Place::Outside(path) => !outside_declares(path, space.other()),
            Place::Module(_) | Place::Unseen => true,
        })
    }

    /// The module that the `self`, `super` and `crate` at the start of a path name, and the rest of the path. `None` when
    /// the module is in another file.
    fn anchor<'f, 'p>(&self, frames: &'f [Rc<Frame>], path: &'p [String]) -> Option<(&'f [Rc<Frame>], &'p [String])> {
        let mut module = innermost_module(frames)?;
        let mut rest = path;
        while let Some((first, inner)) = rest.split_first() {
            match first.as_str() {
                "self" => {}
                "super" => module = innermost_module(&frames[..module])?,
                "crate" if self.crate_root => module = 0,
                "crate" => return None,
                _ => break,
            }
            rest = inner;
        }
        Some((&frames[..=module], rest))
    }

    /// Where `path` leads from inside the module that `frames` end with.
    fn member(&mut self, frames: &[Rc<Frame>], path: &[String], space: Space) -> Found {
        if path.is_empty() {
            return Found { places: vec![Place::Module(frames.to_vec())], declared: space == Space::Types, settled: false };
        }
        self.name(frames, path, space, None)
    }

    /// Where `path` leads when the last of `frames` declares its first name. `importer` holds the module that reads the
    /// names through a glob import, with those around it.
    fn name(&mut self, frames: &[Rc<Frame>], path: &[String], space: Space, importer: Option<&[Rc<Frame>]>) -> Found {
        let (Some(frame), Some((name, rest))) = (frames.last(), path.split_first()) else { return Found::default() };
        if self.too_deep {
            return Found::default();
        }
        let reader = importer.and_then(|importer| importer[innermost_module(importer)?].module);
        let key = (Rc::as_ptr(frame), space, path.to_vec(), reader);
        if let Some(found) = self.known.get(&key) {
            return found.clone();
        }
        let own_space = if rest.is_empty() { space } else { Space::Types };
        let frame_id = Rc::as_ptr(frame);
        let returns = |(open_frame, open_space, open_name, after): &(*const Frame, Space, String, usize)| {
            *open_frame == frame_id && *open_space == own_space && open_name == name && *after <= rest.len()
        };
        if self.open.iter().any(returns) {
            return Found::default();
        }
        if self.open.len() == MAX_STEPS {
            self.too_deep = true;
            return Found::default();
        }
        self.open.push((frame_id, own_space, name.clone(), rest.len()));
        let mut found = Found::default();
        // A name that the importer does not see still hides those of the module's own glob imports.
        let mut hides_globs = false;
        for named in frame.names.get(&(own_space, name.clone())).into_iter().flatten() {
            let occupied = match &named.meaning {
                Meaning::Import(path) => self.occupies(frames, path, own_space),
                Meaning::Module(_) | Meaning::Own => true,
            };
            let settled = occupied && !named.conditional;
            hides_globs |= settled;
            if self.reaches(&named.vis, frames, importer) {
                found.add(self.follow(frames, &named.meaning, rest, space));
                found.declared |= occupied && rest.is_empty();
                found.settled |= settled;
            }
        }
        if !hides_globs {
            self.through_globs(frames, path, space, importer, &mut found);
        }
        self.open.pop();
        self.known.insert(key, found.clone());
        found
    }

    fn follow(&mut self, frames: &[Rc<Frame>], meaning: &Meaning, rest: &[String], space: Space) -> Found {
        match meaning {
            Meaning::Own => Found::unseen(),
            Meaning::Import(path) => self.resolve(frames, &[path.as_slice(), rest].concat(), space),
            Meaning::Module(module) => {
                let mut inside = frames.to_vec();
                inside.push(Rc::clone(module));
                self.member(&inside, rest, space)
            }
        }
    }

    /// Whether an import of `path` declares its name in `space`. An import whose target the file does not show, such as an
    /// item that a macro writes, counts for both spaces.
    fn occupies(&mut self, frames: &[Rc<Frame>], path: &[String], space: Space) -> bool {
        self.resolve(frames, path, space).declared || !self.resolve(frames, path, space.other()).declared
    }

    /// Adds where `path` leads when a glob import declares its first name. The names in another crate or file are
    /// unknown, except those of `std` that lead to a thread.
    fn through_globs(&mut self, frames: &[Rc<Frame>], path: &[String], space: Space, importer: Option<&[Rc<Frame>]>, found: &mut Found) {
        let (Some(frame), Some((name, rest))) = (frames.last(), path.split_first()) else { return };
        let own_space = if rest.is_empty() { space } else { Space::Types };
        // A name read through several globs has to reach the reader of each.
        let reader = importer.map_or(frames, |importer| shared(importer, frames));
        for glob in &frame.globs {
            if !self.reaches(from_ref(&glob.vis), frames, importer) {
                continue;
            }
            let places = self.resolve(frames, &glob.path, Space::Types).places;
            let mut settled = !glob.conditional && !places.is_empty();
            for place in places {
                let member = match place {
                    Place::Module(module) => self.name(&module, path, space, Some(reader)),
                    Place::Outside(outside) if leads_to_a_thread(&outside, name, own_space) => {
                        Found { settled: true, ..Found::outside([outside.as_slice(), path].concat(), space) }
                    }
                    Place::Outside(_) | Place::Unseen => Found::default(),
                };
                settled &= member.settled;
                found.add(member);
            }
            found.settled |= settled;
        }
    }

    /// Whether a name declared in the last of `frames` with the visibilities `vis` reaches the module that `importer` ends
    /// with. A path that does not go through a glob import only compiles when it does.
    fn reaches(&self, vis: &[Visibility], frames: &[Rc<Frame>], importer: Option<&[Rc<Frame>]>) -> bool {
        let Some(importer) = importer else { return true };
        vis.iter().all(|vis| {
            let within = match vis {
                Visibility::Public(_) => return true,
                Visibility::Inherited => innermost_module(frames).map(|module| &frames[module]),
                Visibility::Restricted(limit) => {
                    let path = segments(&limit.path);
                    // A module of another file is around the whole file.
                    let Some((module, rest)) = self.anchor(frames, &path) else { return true };
                    let inner = frames[module.len()..].iter().filter(|frame| frame.module.is_some());
                    module.last().into_iter().chain(inner).nth(rest.len())
                }
            };
            within.is_none_or(|within| importer.iter().any(|frame| frame.is(within)))
        })
    }
}

fn innermost_module(frames: &[Rc<Frame>]) -> Option<usize> {
    frames.iter().rposition(|frame| frame.module.is_some())
}

/// The frames that are around both of two places.
fn shared<'f>(frames: &'f [Rc<Frame>], other: &[Rc<Frame>]) -> &'f [Rc<Frame>] {
    let count = frames.iter().zip(other).take_while(|(frame, other)| frame.is(other)).count();
    &frames[..count]
}

/// Whether a path from outside the file can name something in `space`. Only the names that lead to a thread are known.
fn outside_declares(path: &[String], space: Space) -> bool {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    match path.as_slice() {
        ["std", "thread", "spawn" | "scope"] => space == Space::Values,
        ["std"] | ["std", "thread"] | ["std", "thread", "Builder" | "Scope"] => space == Space::Types,
        _ => true,
    }
}

/// Whether the glob import of a module outside the file brings `name` into `space` as a name that leads to a thread.
fn leads_to_a_thread(module: &[String], name: &str, space: Space) -> bool {
    let known = *module == ["std"] && name == "thread" || *module == ["std", "thread"] && matches!(name, "spawn" | "scope" | "Builder" | "Scope");
    known && outside_declares(&[module, &[name.to_owned()]].concat(), space)
}
