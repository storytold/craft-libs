//! `#[derive(ComponentStyle)]`: the trait from field attributes, and `#[derive(StyleColors)]`: the colour walker of a
//! look nested in a style.

use crate::util::{named_fields, ui_crate, wrapped};
use proc_macro2::TokenStream;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Attribute, DeriveInput, Expr, Field, Ident, Token, Type};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Surface,
    Focus,
    Metrics,
    Text,
    Icon,
    /// A nested look that implements `StyleColors`.
    Colors,
}

/// The colour and look types a style field is walked for without a mark: a field whose type names one of them, through
/// `Option`, `Stateful`, arrays or tuples, holds colours.
const COLOR_TYPES: [&str; 9] = ["StyleColor", "Color32", "Stroke", "Shadow", "SurfaceLook", "TextLook", "IconLook", "FocusLook", "TrackLook"];

/// Whether `ty` names one of [`COLOR_TYPES`] anywhere in it.
fn names_color(ty: &Type) -> bool {
    struct Find(bool);
    impl<'ast> Visit<'ast> for Find {
        fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
            self.0 |= COLOR_TYPES.iter().any(|name| segment.ident == name);
            syn::visit::visit_path_segment(self, segment);
        }
    }
    let mut find = Find(false);
    find.visit_type(ty);
    find.0
}

/// Whether the derive walks `field`: its type names a colour or look type, or it is marked `#[style(colors)]`.
fn walked(field: &Field, part: Option<Part>) -> bool {
    part == Some(Part::Colors) || names_color(&field.ty)
}

/// The part of a field of a `StyleColors` type: only `#[style(colors)]` is accepted.
fn colors_part(field: &Field) -> syn::Result<Option<Part>> {
    let part = part_of(field)?;
    if part.is_some_and(|part| part != Part::Colors) {
        return Err(syn::Error::new_spanned(field, "a `StyleColors` field takes only `#[style(colors)]`"));
    }
    Ok(part)
}

/// The calls that walk each named field holding colours, under the path `at` and the state `state` of the generated
/// `visit_colors_at`, or the state the field declares ([`walk_state`]).
fn color_walks(k: &TokenStream, fields: &[(&Field, Option<Part>)]) -> syn::Result<Vec<TokenStream>> {
    let mut walks = Vec::new();
    for (field, part) in fields.iter().filter(|(field, part)| walked(field, *part)) {
        let Some(member) = field.ident.as_ref() else { continue };
        let name = member.to_string();
        let state = walk_state(k, field, *part)?;
        walks.push(quote!(#k::style::StyleColors::visit_colors_at(&self.#member, &at.field(#name), #state, walk);));
    }
    Ok(walks)
}

/// The interaction states `#[style(shown = "..")]` names, as `State` variants.
const SHOWN_STATES: [(&str, &str); 3] = [("hover", "Hover"), ("pressed", "Pressed"), ("disabled", "Disabled")];

/// The flags `#[style(shown = "..")]` names, as `Flags` constants.
const SHOWN_FLAGS: [&str; 16] = [
    "selected",
    "checked",
    "mixed",
    "expanded",
    "open",
    "invalid",
    "warn",
    "busy",
    "read_only",
    "focused",
    "focus_visible",
    "dragging",
    "drop_target",
    "emphasized",
    "lead",
    "current",
];

/// The state the colours of `field` are walked in: the one `#[style(shown = "..")]` declares for a plain colour the
/// component paints only in that state, `When(FOCUS_VISIBLE)` for the focus ring, which shows only then, else the
/// enclosing state `state`.
fn walk_state(k: &TokenStream, field: &Field, part: Option<Part>) -> syn::Result<TokenStream> {
    if let Some(shown) = shown_of(field)? {
        let text = shown.value();
        if let Some((_, state)) = SHOWN_STATES.iter().find(|(name, _)| *name == text) {
            let state = Ident::new(state, shown.span());
            return Ok(quote!(#k::style::SlotState::Off(#k::style::State::#state)));
        }
        let mut flags = Vec::new();
        for name in text.split('+').map(str::trim) {
            if !SHOWN_FLAGS.contains(&name) {
                return Err(syn::Error::new_spanned(
                    &shown,
                    format!("`shown` takes `hover`, `pressed`, `disabled`, or flags joined by `+`: {}", SHOWN_FLAGS.join(", ")),
                ));
            }
            let flag = Ident::new(&name.to_uppercase(), shown.span());
            flags.push(quote!(#k::style::Flags::#flag));
        }
        let mut union = flags.remove(0);
        for flag in flags {
            union = quote!(#union.union(#flag));
        }
        return Ok(quote!(#k::style::SlotState::When(#union)));
    }
    Ok(if part == Some(Part::Focus) { quote!(#k::style::SlotState::When(#k::style::Flags::FOCUS_VISIBLE)) } else { quote!(state) })
}

/// The value of the field's `#[style(shown = "..")]`. A field that holds a `Stateful` states its states itself, so it
/// takes none.
fn shown_of(field: &Field) -> syn::Result<Option<syn::LitStr>> {
    let mut shown = None;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("style")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("shown") {
                shown = Some(meta.value()?.parse::<syn::LitStr>()?);
            }
            Ok(())
        })?;
    }
    if let Some(shown) = &shown {
        struct Find(bool);
        impl<'ast> Visit<'ast> for Find {
            fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
                self.0 |= segment.ident == "Stateful";
                syn::visit::visit_path_segment(self, segment);
            }
        }
        let mut find = Find(false);
        find.visit_type(&field.ty);
        if find.0 {
            return Err(syn::Error::new_spanned(shown, "a `Stateful` field states its states itself and takes no `shown`"));
        }
    }
    Ok(shown)
}

/// The match arms of an enum's walk: a named field sits under its name, the one field of a tuple variant at the
/// enum's own path, a field of a longer tuple variant under its index.
fn variant_walks(k: &TokenStream, data: &syn::DataEnum) -> syn::Result<Vec<TokenStream>> {
    let mut arms = Vec::new();
    for variant in &data.variants {
        let name = &variant.ident;
        let mut walks = Vec::new();
        let pattern = match &variant.fields {
            syn::Fields::Named(fields) => {
                let mut binds = Vec::new();
                for field in &fields.named {
                    let Some(member) = field.ident.as_ref() else { continue };
                    let part = colors_part(field)?;
                    if walked(field, part) {
                        let text = member.to_string();
                        let state = walk_state(k, field, part)?;
                        binds.push(quote!(#member));
                        walks.push(quote!(#k::style::StyleColors::visit_colors_at(#member, &at.field(#text), #state, walk);));
                    }
                }
                quote!(Self::#name { #(#binds,)* .. })
            }
            syn::Fields::Unnamed(fields) => {
                let one = fields.unnamed.len() == 1;
                let mut binds = Vec::new();
                for (index, field) in fields.unnamed.iter().enumerate() {
                    if walked(field, colors_part(field)?) {
                        let bind = quote::format_ident!("field_{index}");
                        binds.push(quote!(#bind));
                        walks.push(if one {
                            quote!(#k::style::StyleColors::visit_colors_at(#bind, at, state, walk);)
                        } else {
                            quote!(#k::style::StyleColors::visit_colors_at(#bind, &at.index(#index), state, walk);)
                        });
                    } else {
                        binds.push(quote!(_));
                    }
                }
                quote!(Self::#name(#(#binds),*))
            }
            syn::Fields::Unit => quote!(Self::#name),
        };
        arms.push(quote!(#pattern => { #(#walks)* }));
    }
    Ok(arms)
}

/// `impl StyleColors` whose walk is `body`.
fn style_colors_impl(k: &TokenStream, input: &DeriveInput, body: TokenStream) -> TokenStream {
    let ident = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        impl #impl_generics #k::style::StyleColors for #ident #type_generics #where_clause {
            #[allow(unused_variables)]
            fn visit_colors_at(
                &self,
                at: &#k::style::SlotPath<'_>,
                state: #k::style::SlotState,
                walk: &mut #k::style::ColorWalk<'_>,
            ) {
                #body
            }
        }
    }
}

fn part_of(field: &Field) -> syn::Result<Option<Part>> {
    let mut part = None;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("style")) {
        attr.parse_nested_meta(|meta| {
            // Read by `shown_of`.
            if meta.path.is_ident("shown") {
                let _: syn::LitStr = meta.value()?.parse()?;
                return Ok(());
            }
            let found = if meta.path.is_ident("surface") {
                Part::Surface
            } else if meta.path.is_ident("focus") {
                Part::Focus
            } else if meta.path.is_ident("metrics") {
                Part::Metrics
            } else if meta.path.is_ident("text") {
                Part::Text
            } else if meta.path.is_ident("icon") {
                Part::Icon
            } else if meta.path.is_ident("colors") {
                Part::Colors
            } else {
                return Err(meta.error(
                    "a field is `#[style(surface)]`, `#[style(focus)]`, `#[style(metrics)]`, `#[style(text)]`, `#[style(icon)]` or `#[style(colors)]`, and may take `shown = \"..\"`",
                ));
            };
            if part.replace(found).is_some() {
                return Err(meta.error("a field carries one `#[style(..)]` part"));
            }
            Ok(())
        })?;
    }
    Ok(part)
}

fn variants(attrs: &[Attribute]) -> syn::Result<Option<Vec<Expr>>> {
    let mut found = None;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("style")) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("variants") {
                return Err(meta.error("the type takes `#[style(variants = [..])]`"));
            }
            let list: syn::ExprArray = meta.value()?.parse()?;
            found = Some(list.elems.into_iter().collect());
            Ok(())
        })?;
    }
    Ok(found)
}

/// The accessor listing every field marked as one look kind, in field order; `None` when no field is.
fn collector(fields: &[&Field], name: &str, ty: TokenStream) -> Option<TokenStream> {
    if fields.is_empty() {
        return None;
    }
    let name = Ident::new(name, proc_macro2::Span::call_site());
    let adds = fields.iter().filter_map(|field| {
        let member = field.ident.as_ref()?;
        Some(if wrapped(&field.ty, "Option").is_some() { quote!(out.extend(self.#member.as_ref());) } else { quote!(out.push(&self.#member);) })
    });
    Some(quote! {
        fn #name(&self) -> ::std::vec::Vec<&#ty> {
            let mut out = ::std::vec::Vec::new();
            #(#adds)*
            out
        }
    })
}

pub(crate) fn derive(input: TokenStream) -> syn::Result<TokenStream> {
    let k = ui_crate();
    let input: DeriveInput = syn::parse2(input)?;
    let fields = named_fields(&input, "ComponentStyle")?;
    let (mut surface, mut focus, mut metrics): (Option<&Field>, Option<&Field>, Option<&Field>) = (None, None, None);
    let (mut texts, mut icons): (Vec<&Field>, Vec<&Field>) = (Vec::new(), Vec::new());
    let mut parts = Vec::with_capacity(fields.len());
    for field in &fields {
        let part = part_of(field)?;
        parts.push((field, part));
        let slot = match part {
            Some(Part::Text) => {
                texts.push(field);
                continue;
            }
            Some(Part::Icon) => {
                icons.push(field);
                continue;
            }
            Some(Part::Surface) => &mut surface,
            Some(Part::Focus) => &mut focus,
            Some(Part::Metrics) => &mut metrics,
            Some(Part::Colors) | None => continue,
        };
        if slot.replace(field).is_some() {
            return Err(syn::Error::new_spanned(field, "at most one field carries each `#[style(..)]` part"));
        }
    }
    let ident = &input.ident;
    let metrics = metrics.ok_or_else(|| syn::Error::new_spanned(ident, "a style has one field marked `#[style(metrics)]`, of type `Metrics`"))?;
    let accessor = |field: Option<&Field>, name: &str, ty: TokenStream| -> Option<TokenStream> {
        let field = field?;
        let name = Ident::new(name, ident.span());
        let member = field.ident.as_ref()?;
        let body =
            if wrapped(&field.ty, "Option").is_some() { quote!(self.#member.as_ref()) } else { quote!(::core::option::Option::Some(&self.#member)) };
        Some(quote! {
            fn #name(&self) -> ::core::option::Option<&#ty> {
                #body
            }
        })
    };
    let surface = accessor(surface, "surface", quote!(#k::style::SurfaceLook));
    let focus = accessor(focus, "focus", quote!(#k::style::FocusLook));
    let texts = collector(&texts, "texts", quote!(#k::style::TextLook));
    let icons = collector(&icons, "icons", quote!(#k::style::IconLook));
    let metrics_field = &metrics.ident;
    let variants = variants(&input.attrs)?.map(|list| {
        let list = Punctuated::<Expr, Token![,]>::from_iter(list);
        quote!(const VARIANTS: &'static [#k::style::Variant] = &[#list];)
    });
    let walks = color_walks(&k, &parts)?;
    let colors = style_colors_impl(&k, &input, quote!(#(#walks)*));
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        #colors

        impl #impl_generics #k::style::ComponentStyle for #ident #type_generics #where_clause {
            #variants
            #surface
            #focus
            #texts
            #icons

            fn metrics(&self) -> #k::style::Metrics {
                self.#metrics_field
            }

            fn visit_colors(&self, walk: &mut #k::style::ColorWalk<'_>) {
                #k::style::StyleColors::visit_colors_at(self, &#k::style::SlotPath::ROOT, #k::style::SlotState::Any, walk);
            }
        }
    })
}

/// `#[derive(StyleColors)]`: walks every field that holds colours, as `ComponentStyle`'s derive does; on an enum, the
/// fields of the variant the value holds.
pub(crate) fn derive_colors(input: TokenStream) -> syn::Result<TokenStream> {
    let k = ui_crate();
    let input: DeriveInput = syn::parse2(input)?;
    if let syn::Data::Enum(data) = &input.data {
        let arms = variant_walks(&k, data)?;
        let body = if arms.is_empty() { quote!() } else { quote!(match self { #(#arms)* }) };
        return Ok(style_colors_impl(&k, &input, body));
    }
    let fields = named_fields(&input, "StyleColors")?;
    let mut parts = Vec::with_capacity(fields.len());
    for field in &fields {
        parts.push((field, colors_part(field)?));
    }
    let walks = color_walks(&k, &parts)?;
    Ok(style_colors_impl(&k, &input, quote!(#(#walks)*)))
}
