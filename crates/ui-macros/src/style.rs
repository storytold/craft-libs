//! `#[derive(ComponentStyle)]`: the trait from field attributes.

use crate::util::{is_named, named_fields, ui_crate, wrapped};
use proc_macro2::TokenStream;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{Attribute, DeriveInput, Expr, Field, Ident, Token};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Surface,
    Focus,
    Metrics,
    Text,
    Icon,
}

/// Reads `closed = "why"`: why an app can't change the style or the field. `style/open` of craft-design-lint asks for it.
fn closed(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    let why: syn::LitStr = meta.value()?.parse()?;
    if why.value().trim().is_empty() {
        return Err(syn::Error::new_spanned(why, "`closed` says why an app can't change it"));
    }
    Ok(())
}

fn part_of(field: &Field) -> syn::Result<Option<Part>> {
    let mut part = None;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("style")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("closed") {
                return closed(&meta);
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
            } else {
                return Err(
                    meta.error("a field is `#[style(surface)]`, `#[style(focus)]`, `#[style(metrics)]`, `#[style(text)]` or `#[style(icon)]`")
                );
            };
            if part.replace(found).is_some() {
                return Err(meta.error("a field carries one `#[style(..)]` part"));
            }
            Ok(())
        })?;
    }
    Ok(part)
}

/// Whether the type or field with `attrs` is `#[style(closed = "why")]`. Its value was checked by [`closed`].
fn is_closed(attrs: &[Attribute]) -> bool {
    attrs.iter().filter(|attr| attr.path().is_ident("style")).any(|attr| {
        let mut found = false;
        let read = attr.parse_nested_meta(|meta| {
            found |= meta.path.is_ident("closed");
            if meta.input.peek(Token![=]) { meta.value()?.parse::<Expr>().map(drop) } else { Ok(()) }
        });
        read.is_ok() && found
    })
}

/// The list of the open fields for the suite's check of adjusted looks. A style outside this repository has none: the
/// check is of the shared components.
fn open_fields(k: &TokenStream, input: &DeriveInput, fields: &[Field]) -> Option<TokenStream> {
    let shared = std::env::var("CARGO_PKG_REPOSITORY").is_ok_and(|repository| repository == env!("CARGO_PKG_REPOSITORY"));
    if !shared || is_closed(&input.attrs) {
        return None;
    }
    let open = fields.iter().filter(|field| matches!(field.vis, syn::Visibility::Public(_)));
    let open: Vec<_> = open.filter_map(|field| field.ident.as_ref()).collect();
    (!open.is_empty()).then(|| quote!(#k::__open_style_fields!(#(#open)*);))
}

fn variants(attrs: &[Attribute]) -> syn::Result<Option<Vec<Expr>>> {
    let mut found = None;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("style")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("closed") {
                return closed(&meta);
            }
            if !meta.path.is_ident("variants") {
                return Err(meta.error("the type takes `#[style(variants = [..])]` and `#[style(closed = \"why\")]`"));
            }
            let list: syn::ExprArray = meta.value()?.parse()?;
            found = Some(list.elems.into_iter().collect());
            Ok(())
        })?;
    }
    Ok(found)
}

/// Whether `field` is a `FocusLook` or an `Option` of one.
fn is_ring(field: &Field) -> bool {
    is_named(wrapped(&field.ty, "Option").unwrap_or(&field.ty), "FocusLook")
}

/// Whether `field`, which is `#[style(focus)]`, is the colour of a focus mark the component draws itself. Any other type is
/// the ring's, so a ring under another name goes to the pipeline and a wrong type doesn't compile.
fn is_mark(field: &Field) -> bool {
    ["StyleColor", "Stateful", "ResizeLineLook"].iter().any(|name| is_named(&field.ty, name))
}

/// What keeps the keyboard focus visible in `field` after an adjustment: the ring and the surface the pipeline paints are
/// marked for its paint step, a focus mark of the component's own comes back where it is hidden. A ring that no
/// `#[style(focus)]` hands to the pipeline is one the component draws itself.
fn keep_focus(k: &TokenStream, field: &Field, part: Option<Part>) -> Option<TokenStream> {
    let member = field.ident.as_ref()?;
    match part {
        Some(Part::Surface) => Some(quote!(#k::style::GuardFocus::guard(&mut self.#member, &was.#member, cx);)),
        Some(Part::Focus) if !is_mark(field) => Some(quote!(#k::style::GuardFocus::guard(&mut self.#member, &was.#member, cx);)),
        Some(Part::Focus) => Some(quote!(#k::style::FocusMark::restore(&mut self.#member, &was.#member);)),
        None if is_ring(field) => Some(quote!(#k::style::FocusMark::restore(&mut self.#member, &was.#member);)),
        _ => None,
    }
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
    let mut kept = Vec::new();
    for field in &fields {
        let part = part_of(field)?;
        kept.extend(keep_focus(&k, field, part));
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
            Some(Part::Focus) if is_mark(field) => continue,
            Some(Part::Focus) => &mut focus,
            Some(Part::Metrics) => &mut metrics,
            None => continue,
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
    let keep_focus = (!kept.is_empty()).then(|| {
        quote! {
            fn keep_focus(&mut self, was: &Self, cx: &#k::style::StyleCx<'_>) {
                let _ = cx;
                #(#kept)*
            }
        }
    });
    let open_fields = open_fields(&k, &input, &fields);
    let variants = variants(&input.attrs)?.map(|list| {
        let list = Punctuated::<Expr, Token![,]>::from_iter(list);
        quote!(const VARIANTS: &'static [#k::style::Variant] = &[#list];)
    });
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #k::style::ComponentStyle for #ident #type_generics #where_clause {
            #variants
            #surface
            #focus
            #texts
            #icons

            fn metrics(&self) -> #k::style::Metrics {
                self.#metrics_field
            }

            #keep_focus
            #open_fields
        }
    })
}
