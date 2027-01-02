//! What one file says about its types and impls, shared by the rules that read item shapes.
//!
//! A type is a component when the file derives or attributes it as one, or implements `Component` for it.
//! Types defined in another file are not known; rules that need a type's definition skip them.

use std::collections::HashMap;

use syn::visit::{self, Visit};
use syn::{Attribute, Item, ItemImpl, ItemMod, Visibility};

use crate::rules::is_test_attr;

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Held {
    /// It is one value, also behind a reference or in a `Box`, an `Rc` or an `Arc`.
    One,
    /// It is an `Option`, a list or another type around the values.
    Within,
    /// It is a pair of a position and a value, or an iterator or an `Option` of such pairs.
    Counted,
}

impl Held {
    /// What is inside a wrapper that holds values this way.
    pub(crate) fn inside(self) -> Self {
        if self == Self::Counted { self } else { Self::One }
    }
}

/// The facts of the type names a file mentions.
#[derive(Clone, Debug, Default)]
pub struct Types {
    by_name: HashMap<String, TypeFacts>,
    /// [`TypeFacts::holding`] of the types that each module of the file defines or imports, by the path of the module in the
    /// file. Two modules can give one name to two types.
    holding: HashMap<Vec<String>, HashMap<String, Vec<Holding>>>,
}

impl Types {
    pub(crate) fn get(&self, name: &str) -> Option<&TypeFacts> {
        self.by_name.get(name)
    }

    pub(crate) fn insert(&mut self, name: String, facts: TypeFacts) {
        self.by_name.insert(name, facts);
    }

    /// The variants that hold their own enum, of the type that is `name` in the module at the path `module` in the file.
    /// `None` when the crate's facts do not have the type.
    pub(crate) fn holding(&self, module: &[String], name: &str) -> Option<&[Holding]> {
        self.holding.get(module)?.get(name).map(Vec::as_slice)
    }

    pub(crate) fn insert_holding(&mut self, module: &[String], name: String, holding: Vec<Holding>) {
        self.holding.entry(module.to_vec()).or_default().insert(name, holding);
    }

    /// `self` with every entry of `over` replacing the entry of that name.
    pub(crate) fn overlaid(mut self, over: &Types) -> Self {
        self.by_name.extend(over.by_name.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.holding.extend(over.holding.iter().map(|(k, v)| (k.clone(), v.clone())));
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
        let held = if is_one(&field.ty, is_item) { Held::One } else { Held::Within };
        names.found.then(|| (field.ident.as_ref().map_or_else(|| at.to_string(), ToString::to_string), held))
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

/// Whether `ty` is the type itself, also behind a reference or in a `Box`, an `Rc` or an `Arc`.
fn is_one(ty: &syn::Type, is_item: &dyn Fn(&[String]) -> bool) -> bool {
    match ty {
        syn::Type::Reference(inner) => is_one(&inner.elem, is_item),
        syn::Type::Paren(inner) => is_one(&inner.elem, is_item),
        syn::Type::Group(inner) => is_one(&inner.elem, is_item),
        syn::Type::Path(ty) if ty.qself.is_none() => {
            let Some(last) = ty.path.segments.last() else { return false };
            let pointer = ["Box", "Rc", "Arc"].iter().any(|pointer| last.ident == pointer);
            match &last.arguments {
                syn::PathArguments::AngleBracketed(inner) if pointer => {
                    inner.args.iter().any(|arg| matches!(arg, syn::GenericArgument::Type(ty) if is_one(ty, is_item)))
                }
                _ => leads_to(&ty.path, is_item),
            }
        }
        _ => false,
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
