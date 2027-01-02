//! What one file says about its types and impls, shared by the rules that read item shapes.
//!
//! A type is a component when the file derives or attributes it as one, or implements `Component` for it.
//! Types defined in another file are not known; rules that need a type's definition skip them.

use std::collections::{HashMap, HashSet};

use syn::visit::{self, Visit};
use syn::{Attribute, Item, ItemImpl, ItemMod, Visibility};

use crate::rules::{flatten_use, is_test_attr};

/// Facts about one type name.
#[derive(Clone, Debug, Default)]
pub struct TypeFacts {
    /// The facts come from the type's definition.
    pub defined: bool,
    /// Declared `pub` without a restriction.
    pub public: bool,
    /// Derived, attributed or implemented as a `Component`.
    pub component: bool,
    /// Carries `#[derive(Component)]`, which registers the type.
    pub derives_component: bool,
    /// Carries `#[derive(Pattern)]`, which registers the type.
    pub derives_pattern: bool,
    /// Named in a `register_contract!(..)` anywhere in its crate.
    pub registered: bool,
    /// Derives `Props` or has a `#[prop]` field.
    pub props: bool,
    /// Implements or derives the `Pattern` marker.
    pub pattern: bool,
    /// Carries `#[component(.., overlay, ..)]`.
    pub overlay_attr: bool,
    /// Derives `ComponentStyle`.
    pub component_style: bool,
    /// The `type Style = ..` of its `impl Component`.
    pub style_type: Option<String>,
    /// The variants of an enum with a field whose type names the enum itself, such as `Box<Self>` or `Vec<Row>`.
    pub holding: Vec<Holding>,
}

/// A variant that holds a value of its own enum.
#[derive(Clone, Debug)]
pub struct Holding {
    pub variant: String,
    /// The number of its fields.
    pub len: usize,
    /// The fields that hold the value, by name or by position.
    pub fields: Vec<(String, Held)>,
}

/// How a field or a name holds values of an enum.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Held {
    /// It is one value, also behind a reference or in a `Box`, an `Rc` or an `Arc`.
    One,
    /// It is an `Option`, a list, an iterator or another type around what the inner one describes.
    Each(Box<Held>),
    /// It is a tuple. A field that holds no value is `None`.
    Tuple(Vec<Option<Held>>),
    /// It is a map with these keys and values.
    Map(Payload, Payload),
    /// It is a `Result` with this in its `Ok` and this in its `Err`.
    Outcome(Payload, Payload),
}

/// What one of the two sides of a map or a `Result` holds; `None` when it holds no value of the enum.
type Payload = Option<Box<Held>>;

impl Held {
    /// An `Option`, a list or an iterator of `inner`.
    pub(crate) fn each(inner: Self) -> Self {
        Self::Each(Box::new(inner))
    }

    /// What a loop, a `?`, an `unwrap` or a pattern such as `Some(_)` or `Ok(_)` takes out of it.
    pub(crate) fn item(&self) -> Option<Self> {
        match self {
            Self::One | Self::Tuple(_) => None,
            Self::Each(inner) => Some(inner.as_ref().clone()),
            Self::Map(key, value) => Some(Self::Tuple(vec![key.as_deref().cloned(), value.as_deref().cloned()])),
            Self::Outcome(value, _) => value.as_deref().cloned(),
        }
    }

    /// What an index or a key finds in it.
    pub(crate) fn element(&self) -> Option<Self> {
        if let Self::Map(_, value) = self { value.as_deref().cloned() } else { self.item() }
    }

    /// What the `Err` of a `Result` holds.
    pub(crate) fn error(&self) -> Option<Self> {
        if let Self::Outcome(_, error) = self { error.as_deref().cloned() } else { None }
    }
}

/// A type and its variants that hold a value of it.
#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub home: Home,
    /// Empty for a struct, and for an enum that does not hold itself.
    pub holding: Vec<Holding>,
}

/// Where a type is declared, which tells it from another one of its name.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Home {
    /// The crate, the module and the name.
    Crate(String, Vec<String>, String),
    /// The line and the column of the name in the file that is checked.
    File(usize, usize),
}

/// The names of `path`. One that starts with `::` has `::` in front, so it leads to no module of the file.
pub(crate) fn segments(path: &syn::Path) -> Vec<String> {
    let start = path.leading_colon.iter().map(|_| "::".to_owned());
    start.chain(path.segments.iter().map(|segment| segment.ident.to_string())).collect()
}

/// The names that `import` brings in with the path of each, which starts with `::` where the item does. Globs are left out.
pub(crate) fn imported(import: &syn::ItemUse) -> impl Iterator<Item = (String, Vec<String>)> + use<> {
    let mut names = Vec::new();
    let mut start: Vec<String> = import.leading_colon.iter().map(|_| "::".to_owned()).collect();
    flatten_use(&mut start, &import.tree, &mut names);
    names.into_iter().filter_map(|(name, path)| Some((name?, path)))
}

/// The names that `use` items bring in, with the path of each.
pub(crate) type Imports = HashMap<String, Vec<String>>;

/// `path` with the imports of one module or block followed from its first name, until `stays` accepts the path or no import
/// has the name. Each import is followed once, so imports that lead to each other end.
pub(crate) fn through_imports(imports: &Imports, mut path: Vec<String>, stays: &dyn Fn(&[String]) -> bool) -> Vec<String> {
    let mut followed = HashSet::new();
    while !stays(&path)
        && let Some((name, import)) = path.first().and_then(|first| imports.get_key_value(first))
        && followed.insert(name)
    {
        path = [import.as_slice(), &path[1..]].concat();
    }
    path
}

/// The items declared in `block`.
pub(crate) fn items_of(block: &syn::Block) -> impl Iterator<Item = &Item> {
    block.stmts.iter().filter_map(|statement| if let syn::Stmt::Item(item) = statement { Some(item) } else { None })
}

/// The facts of the type names a file mentions.
#[derive(Clone, Debug, Default)]
pub struct Types {
    by_name: HashMap<String, TypeFacts>,
    /// The types that each module of the file defines, imports or names by a path, by the path of the module in the file and
    /// by the name or the path, as in `rows::Row`. Two modules can give one name to two types.
    definitions: HashMap<Vec<String>, HashMap<String, Definition>>,
}

impl Types {
    pub(crate) fn get(&self, name: &str) -> Option<&TypeFacts> {
        self.by_name.get(name)
    }

    pub(crate) fn insert(&mut self, name: String, facts: TypeFacts) {
        self.by_name.insert(name, facts);
    }

    /// The type that the module at the path `module` in the file calls `name`, which can be a path. `None` when the crate's
    /// facts do not have the type.
    pub(crate) fn definition(&self, module: &[String], name: &str) -> Option<&Definition> {
        self.definitions.get(module)?.get(name)
    }

    pub(crate) fn insert_definition(&mut self, module: &[String], name: String, definition: Definition) {
        self.definitions.entry(module.to_vec()).or_default().insert(name, definition);
    }

    /// `self` with every entry of `over` replacing the entry of that name.
    pub(crate) fn overlaid(mut self, over: &Types) -> Self {
        self.by_name.extend(over.by_name.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.definitions.extend(over.definitions.iter().map(|(k, v)| (k.clone(), v.clone())));
        self
    }
}

/// [`flat_items`] of a whole file: none for a file that is test code itself (`#![cfg(test)]`).
pub(crate) fn file_items(file: &syn::File) -> Vec<&Item> {
    if file.attrs.iter().any(is_test_attr) { Vec::new() } else { flat_items(&file.items) }
}

/// Every item of the list, inline modules included; test code is left out.
pub(crate) fn flat_items<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<&'a Item> {
    flat_items_in(items, &|_| true)
}

/// [`flat_items`] without what the inline modules `enter` refuses hold.
pub(crate) fn flat_items_in<'a>(items: impl IntoIterator<Item = &'a Item>, enter: &dyn Fn(&ItemMod) -> bool) -> Vec<&'a Item> {
    let mut out = Vec::new();
    walk(items, enter, &mut out);
    out
}

fn walk<'a>(items: impl IntoIterator<Item = &'a Item>, enter: &dyn Fn(&ItemMod) -> bool, out: &mut Vec<&'a Item>) {
    for item in items {
        if attrs_of(item).iter().any(is_test_attr) {
            continue;
        }
        out.push(item);
        if let Item::Mod(m) = item
            && let Some((_, inner)) = &m.content
            && enter(m)
        {
            walk(inner, enter, out);
        }
    }
}

fn attrs_of(item: &Item) -> &[Attribute] {
    match item {
        Item::Struct(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        _ => &[],
    }
}

/// The last identifier of a `derive(..)` list entry, for every derive attribute in `attrs`.
pub(crate) fn derives(attrs: &[Attribute]) -> Vec<String> {
    let mut names = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("derive")) {
        let _ = attr.parse_nested_meta(|meta| {
            if let Some(last) = meta.path.segments.last() {
                names.push(last.ident.to_string());
            }
            Ok(())
        });
    }
    names
}

/// Whether the attribute is `name(..)` with `word` as one of its own top-level identifiers (not one nested in a group).
pub(crate) fn attr_names(attr: &Attribute, name: &str, word: &str) -> bool {
    attr.path().is_ident(name)
        && matches!(&attr.meta, syn::Meta::List(l) if l.tokens.clone().into_iter().any(|t| matches!(t, proc_macro2::TokenTree::Ident(i) if i == word)))
}

/// The last identifier of an impl's self type.
pub(crate) fn self_name(imp: &ItemImpl) -> Option<String> {
    let mut ty = &*imp.self_ty;
    while let syn::Type::Reference(r) = ty {
        ty = &r.elem;
    }
    match ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        _ => None,
    }
}

/// The last identifier of an impl's trait path.
pub(crate) fn trait_name(imp: &ItemImpl) -> Option<String> {
    imp.trait_.as_ref().and_then(|(_, path, _)| path.segments.last()).map(|s| s.ident.to_string())
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

/// The facts a type's definition gives.
pub(crate) fn definition(item: &Item) -> Option<(String, TypeFacts)> {
    let (ident, attrs, vis) = match item {
        Item::Struct(s) => (&s.ident, &s.attrs, &s.vis),
        Item::Enum(e) => (&e.ident, &e.attrs, &e.vis),
        _ => return None,
    };
    let derived = derives(attrs);
    let has_prop_field = matches!(item, Item::Struct(s) if s.fields.iter().any(|f| f.attrs.iter().any(|a| a.path().is_ident("prop"))));
    let facts = TypeFacts {
        defined: true,
        public: is_public(vis),
        component: derived.iter().any(|d| d == "Component") || attrs.iter().any(|a| a.path().is_ident("component")),
        derives_component: derived.iter().any(|d| d == "Component"),
        registered: false,
        props: derived.iter().any(|d| d == "Props") || has_prop_field,
        derives_pattern: derived.iter().any(|d| d == "Pattern"),
        pattern: derived.iter().any(|d| d == "Pattern"),
        overlay_attr: attrs.iter().any(|a| attr_names(a, "component", "overlay")),
        component_style: derived.iter().any(|d| d == "ComponentStyle"),
        style_type: None,
        holding: if let Item::Enum(item) = item { variants_holding(item, &|path| matches!(path, [only] if item.ident == only)) } else { Vec::new() },
    };
    Some((ident.to_string(), facts))
}

/// The variants of `item` that hold a value of `item`. `is_item` tells whether a path in a field leads to `item`; `Self` always
/// does.
pub(crate) fn variants_holding(item: &syn::ItemEnum, is_item: &dyn Fn(&[String]) -> bool) -> Vec<Holding> {
    let held = |(at, field): (usize, &syn::Field)| {
        let mut names = Names { is_item, found: false };
        names.visit_type(&field.ty);
        // A type that `shape` does not read, such as `dyn Iterator<Item = Row>`, counts as a list.
        let held = || shape(&field.ty, is_item).unwrap_or_else(|| Held::each(Held::One));
        names.found.then(|| (field.ident.as_ref().map_or_else(|| at.to_string(), ToString::to_string), held()))
    };
    let holding = |variant: &syn::Variant| {
        let fields: Vec<_> = variant.fields.iter().enumerate().filter_map(held).collect();
        (!fields.is_empty()).then(|| Holding { variant: variant.ident.to_string(), len: variant.fields.len(), fields })
    };
    item.variants.iter().filter_map(holding).collect()
}

fn leads_to(path: &syn::Path, is_item: &dyn Fn(&[String]) -> bool) -> bool {
    let segments: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    matches!(segments.as_slice(), [only] if only == "Self") || is_item(&segments)
}

/// How a value of the type `ty` holds values of the type that `is_item` knows; `None` when `ty` does not show that it does.
fn shape(ty: &syn::Type, is_item: &dyn Fn(&[String]) -> bool) -> Option<Held> {
    match ty {
        syn::Type::Reference(inner) => shape(&inner.elem, is_item),
        syn::Type::Paren(inner) => shape(&inner.elem, is_item),
        syn::Type::Group(inner) => shape(&inner.elem, is_item),
        syn::Type::Slice(list) => shape(&list.elem, is_item).map(Held::each),
        syn::Type::Array(list) => shape(&list.elem, is_item).map(Held::each),
        syn::Type::Tuple(tuple) => {
            let parts: Vec<_> = tuple.elems.iter().map(|part| shape(part, is_item)).collect();
            parts.iter().any(Option::is_some).then_some(Held::Tuple(parts))
        }
        syn::Type::Path(ty) if ty.qself.is_none() => {
            let last = ty.path.segments.last()?;
            let syn::PathArguments::AngleBracketed(arguments) = &last.arguments else {
                return leads_to(&ty.path, is_item).then_some(Held::One);
            };
            let mut inner = arguments.args.iter().filter_map(|argument| match argument {
                syn::GenericArgument::Type(ty) => Some(shape(ty, is_item)),
                syn::GenericArgument::AssocType(bound) => Some(shape(&bound.ty, is_item)),
                _ => None,
            });
            let sides = match last.ident.to_string().as_str() {
                "Box" | "Rc" | "Arc" => return inner.next()?,
                "Result" => Held::Outcome,
                "HashMap" | "BTreeMap" | "IndexMap" => Held::Map,
                _ if leads_to(&ty.path, is_item) => return Some(Held::One),
                _ => return inner.flatten().next().map(Held::each),
            };
            let (first, second) = (inner.next().flatten(), inner.next().flatten());
            (first.is_some() || second.is_some()).then(|| sides(first.map(Box::new), second.map(Box::new)))
        }
        _ => None,
    }
}

/// Looks for a type that `is_item` knows. The parameters and the result of a function type are no values that it holds.
struct Names<'a> {
    is_item: &'a dyn Fn(&[String]) -> bool,
    found: bool,
}

impl<'ast> Visit<'ast> for Names<'_> {
    fn visit_type_path(&mut self, ty: &'ast syn::TypePath) {
        self.found |= ty.qself.is_none() && leads_to(&ty.path, self.is_item);
        visit::visit_type_path(self, ty);
    }

    fn visit_type_bare_fn(&mut self, _: &'ast syn::TypeBareFn) {}

    fn visit_parenthesized_generic_arguments(&mut self, _: &'ast syn::ParenthesizedGenericArguments) {}
}

/// What a trait impl adds to its self type's facts.
pub(crate) fn add_impl(facts: &mut TypeFacts, imp: &ItemImpl) {
    match trait_name(imp).as_deref() {
        Some("Component") => {
            facts.component = true;
            facts.style_type = imp.items.iter().find_map(|i| match i {
                syn::ImplItem::Type(t) if t.ident == "Style" => match &t.ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                },
                _ => None,
            });
        }
        Some("Pattern") => facts.pattern = true,
        _ => {}
    }
}

/// The identifiers inside the `register_contract!(..)` invocations among `items`.
pub(crate) fn registered_idents<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<String> {
    fn idents(tokens: proc_macro2::TokenStream, names: &mut Vec<String>) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Ident(ident) => names.push(ident.to_string()),
                proc_macro2::TokenTree::Group(group) => idents(group.stream(), names),
                _ => {}
            }
        }
    }
    let mut names = Vec::new();
    for item in flat_items(items) {
        if let Item::Macro(m) = item
            && m.mac.path.segments.last().is_some_and(|s| s.ident == "register_contract")
        {
            idents(m.mac.tokens.clone(), &mut names);
        }
    }
    names
}

/// Facts from this file alone: the fallback when no crate-wide facts are known.
pub(crate) fn collect(file: &syn::File) -> Types {
    let mut types = Types::default();
    let items = flat_items(&file.items);
    for (name, facts) in items.iter().filter_map(|i| definition(i)) {
        types.by_name.insert(name, facts);
    }
    for item in &items {
        if let Item::Impl(imp) = item
            && let Some(name) = self_name(imp)
        {
            add_impl(types.by_name.entry(name).or_default(), imp);
        }
    }
    for name in registered_idents(&file.items) {
        if let Some(facts) = types.by_name.get_mut(&name) {
            facts.registered = true;
        }
    }
    types
}
