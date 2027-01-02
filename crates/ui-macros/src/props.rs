//! `#[derive(Props)]`: one setter per `#[prop]` field, and the forwarding setters of a `#[collection]` or
//! `#[container]` field.

use crate::util::{is_named, named_fields, ui_crate, wrapped};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Attribute, DeriveInput, Field, GenericArgument, Ident, LitStr, Meta, PathArguments, Type, TypeParamBound};

#[derive(Default)]
struct Prop {
    into: bool,
    optional: bool,
    flag: bool,
    must_use: bool,
    boxed: bool,
    /// The trait-object bounds of a `boxed = ".."` option, for a field whose type is an alias of the box.
    boxed_bounds: Option<syn::punctuated::Punctuated<TypeParamBound, syn::Token![+]>>,
    name: Option<Ident>,
    func: Option<TypeParamBound>,
    /// The setter's visibility from `vis = ".."`; `pub` when absent.
    vis: Option<syn::Visibility>,
}

/// The declared quantity of a `quantity = ".."` option: it states that a numeric prop is not a size, for the
/// `props/point-size` lint. It changes no generated code.
fn read_quantity(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    let quantity: LitStr = meta.value()?.parse()?;
    if quantity.value().trim().is_empty() {
        return Err(syn::Error::new(quantity.span(), "`quantity` names what the number measures, such as \"opacity\" or \"count\""));
    }
    Ok(())
}

fn parse_prop(attr: &Attribute) -> syn::Result<Prop> {
    let mut prop = Prop::default();
    if matches!(attr.meta, Meta::Path(_)) {
        return Ok(prop);
    }
    attr.parse_nested_meta(|meta| {
        if meta.path.is_ident("into") {
            prop.into = true;
        } else if meta.path.is_ident("optional") {
            prop.optional = true;
        } else if meta.path.is_ident("flag") {
            prop.flag = true;
        } else if meta.path.is_ident("must_use") {
            prop.must_use = true;
        } else if meta.path.is_ident("boxed") {
            prop.boxed = true;
            if meta.input.peek(syn::Token![=]) {
                let bounds: LitStr = meta.value()?.parse()?;
                prop.boxed_bounds = Some(
                    bounds
                        .parse_with(syn::punctuated::Punctuated::parse_separated_nonempty)
                        .map_err(|_| syn::Error::new(bounds.span(), "`boxed` names the trait bounds, such as \"Fn(&K) -> bool + 'a\""))?,
                );
            }
        } else if meta.path.is_ident("name") {
            let name: LitStr = meta.value()?.parse()?;
            prop.name = Some(name.parse().map_err(|_| syn::Error::new(name.span(), "`name` is the setter's identifier"))?);
        } else if meta.path.is_ident("func") {
            let bound: LitStr = meta.value()?.parse()?;
            prop.func = Some(bound.parse().map_err(|_| syn::Error::new(bound.span(), "`func` is a closure bound such as \"Fn(&K) -> bool\""))?);
        } else if meta.path.is_ident("vis") {
            let vis: LitStr = meta.value()?.parse()?;
            prop.vis = Some(vis.parse().map_err(|_| syn::Error::new(vis.span(), "`vis` is a visibility such as \"pub(crate)\""))?);
        } else if meta.path.is_ident("quantity") {
            read_quantity(&meta)?;
        } else {
            return Err(meta.error(
                "unknown `prop` option; expected `into`, `optional`, `flag`, `must_use`, `boxed`, `boxed = \"..\"`, `name = \"..\"`, `func = \"..\"`, `vis = \"..\"` or `quantity = \"..\"`",
            ));
        }
        Ok(())
    })?;
    Ok(prop)
}

/// The first lifetime argument of a path type such as `RowTest<'a, K>`.
fn lifetime_of(ty: &Type) -> Option<&syn::Lifetime> {
    let Type::Path(path) = ty else { return None };
    let PathArguments::AngleBracketed(arguments) = &path.path.segments.last()?.arguments else { return None };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Lifetime(lifetime) => Some(lifetime),
        _ => None,
    })
}

fn setter(field: &Field, attr: &Attribute) -> syn::Result<TokenStream> {
    let Some(field_name) = &field.ident else {
        return Err(syn::Error::new_spanned(field, "`#[prop]` needs a named field"));
    };
    let prop = parse_prop(attr)?;
    let docs: Vec<_> = field.attrs.iter().filter(|attr| attr.path().is_ident("doc")).collect();
    if docs.is_empty() {
        return Err(syn::Error::new_spanned(field_name, "a `#[prop]` needs a doc comment: it becomes the setter's documentation"));
    }
    let name = prop.name.as_ref().unwrap_or(field_name);
    let vis = prop.vis.as_ref().map_or_else(|| quote!(pub), |vis| quote!(#vis));
    let must_use = prop.must_use.then(|| quote!(#[must_use]));
    let ty = &field.ty;
    if prop.optional && (wrapped(ty, "Option").is_none() || prop.into || prop.flag || prop.boxed || prop.func.is_some()) {
        return Err(syn::Error::new_spanned(ty, "`optional` is for an Option field and takes no conversion"));
    }
    let (parameter, stored) = if prop.optional {
        (quote!(value: #ty), quote!(value))
    } else if prop.flag {
        if prop.into || !is_named(ty, "bool") {
            return Err(syn::Error::new_spanned(ty, "`flag` is for a `bool` field and takes no `into`"));
        }
        let body = quote!(self.#field_name = true;);
        return Ok(quote! {
            #(#docs)*
            #must_use
            #vis fn #name(mut self) -> Self {
                #body
                self
            }
        });
    } else if prop.boxed {
        let object = wrapped(ty, "Option").and_then(|inner| wrapped(inner, "Box")).and_then(|boxed| match boxed {
            Type::TraitObject(object) => Some(object.bounds.clone()),
            _ => None,
        });
        let Some(bounds) = prop.boxed_bounds.clone().or(object) else {
            return Err(syn::Error::new_spanned(
                ty,
                "`boxed` is for an `Option<Box<dyn Trait>>` field, or an alias of the box with `boxed = \"Trait\"`: the setter takes any `T: Trait`",
            ));
        };
        return Ok(quote! {
            #(#docs)*
            #must_use
            #vis fn #name<T: #bounds>(mut self, value: T) -> Self {
                self.#field_name = ::core::option::Option::Some(::std::boxed::Box::new(value));
                self
            }
        });
    } else if let Some(bound) = &prop.func {
        let Some(inner) = wrapped(ty, "Option") else {
            return Err(syn::Error::new_spanned(ty, "`func` is for an `Option<Named>` field, where `Named::new` takes the closure"));
        };
        let lifetime =
            lifetime_of(inner).ok_or_else(|| syn::Error::new_spanned(inner, "`func` needs the named type to carry the closure's lifetime"))?;
        (quote!(value: impl #bound + #lifetime), quote!(::core::option::Option::Some(<#inner>::new(value))))
    } else if let Some(inner) = wrapped(ty, "Option") {
        if prop.into {
            (quote!(value: impl ::core::convert::Into<#inner>), quote!(::core::option::Option::Some(value.into())))
        } else {
            (quote!(value: #inner), quote!(::core::option::Option::Some(value)))
        }
    } else if prop.into || is_named(ty, "String") {
        (quote!(value: impl ::core::convert::Into<#ty>), quote!(value.into()))
    } else {
        (quote!(value: #ty), quote!(value))
    };
    Ok(quote! {
        #(#docs)*
        #must_use
        #vis fn #name(mut self, #parameter) -> Self {
            self.#field_name = #stored;
            self
        }
    })
}

/// A forwarded builder: its name, its parameter type as written in the expansion (empty for a builder with no
/// parameter; `$ui` stands for the path of the framework crate), and its doc line.
type Forwarded = (&'static str, &'static str, &'static str);

/// The public `CollectionProps` builders a `#[collection]` field forwards. A new `CollectionProps` builder is added
/// here.
const COLLECTION: &[Forwarded] = &[
    ("select", "$ui::contract::SelectMode", "What the user can select."),
    ("reorder", "$ui::contract::ReorderRule", "Rows reorder by dragging and by the stacking keys (Cmd/Ctrl+[ and ]) or the scheme's keys."),
    ("rename", "bool", "Rows rename in place: a double click on the label, F2 or the rename command opens the editor."),
    (
        "rename_column",
        "$ui::contract::ColumnKey",
        "A double click on this column of a renamable row opens its rename editor; elsewhere on the row it activates.",
    ),
    ("slow_click_rename", "bool", "A plain click on the label of the only selected row, with no second click following, opens its rename editor."),
    (
        "rename_selects_name",
        "bool",
        "The rename editor selects the name without its extension, the text before its last dot, as a file browser renames a file.",
    ),
    (
        "rename_max_utf16_units",
        "usize",
        "The rename editor takes text up to this many UTF-16 units, cut at whole characters. A longer name stays whole.",
    ),
    (
        "rename_first_line",
        "bool",
        "The rename editor keeps only the first line of typed, pasted or dictated text; off, a pasted line break becomes a space.",
    ),
    (
        "label_double_click_rename",
        "bool",
        "A double click on the label of a renamable row opens its rename editor; elsewhere on the row it activates, on the release.",
    ),
    (
        "rename_on_name_only",
        "bool",
        "A double click on the rename column renames only on the row's painted name; elsewhere in the column it activates.",
    ),
    ("rename_ignores_down", "bool", "The plain Down arrow does nothing in the rename editor; off, it commits the name and moves the lead."),
    ("rename_plain_enter", "bool", "Shift+Enter and Ctrl/Cmd+Enter do nothing in the rename editor; off, they commit the name."),
    ("columns", "::std::vec::Vec<$ui::contract::ColumnSpec>", "The columns."),
    (
        "sort",
        "impl ::core::convert::Into<::core::option::Option<$ui::contract::ColumnSort>>",
        "The order the app sorted the rows in, drawn on the column's header.",
    ),
    ("activate", "$ui::contract::ActivateOn", "Which gesture activates a row."),
    ("striped", "bool", "Odd rows are tinted: the item reads `ItemCx::row.striped`."),
    ("allow_empty", "bool", "A press on the empty space below the rows empties the selection."),
    (
        "escape_clears",
        "bool",
        "Escape on the focused multi-select collection empties the selection, unless it closes the popover, flyout, menu or dialog around \
         it; off, it stays with the commands around it.",
    ),
    ("select_all", "bool", "Select All on the focused multi-select collection selects its rows; off, it stays with the commands around it."),
    ("lead_on_open", "$ui::contract::LeadOnOpen", "Where the lead lands when rows first show."),
    (
        "settled_lead",
        "$ui::contract::SettledLead",
        "What is reported when the row of a lead that no key had placed leaves the source and the lead goes to the row now in its place.",
    ),
    ("hover_lead", "$ui::contract::HoverLead", "What the pointer moving over the rows changes: nothing, the lead, or the lead and the selection."),
    ("arrows_select", "bool", "The arrow keys select the row they move the lead to; off, they move the lead only."),
    ("arrows_wrap", "bool", "The arrow keys wrap from the last item to the first and back."),
    ("type_ahead", "bool", "Typed letters move the lead to the next item whose text starts with them; off, they stay shortcut candidates."),
    (
        "rows_stamp",
        "u64",
        "The rows are the set `stamp` names (a filtered set, for example); the lead and selection start over when the stamp changes.",
    ),
    ("focus_on_press", "bool", "A primary press moves key focus to the collection; off, it picks and activates and focus stays where it is."),
    ("empty", "impl ::core::convert::Into<$ui::runtime::env::Label>", "The text of the empty state."),
    ("space", "$ui::contract::SpaceAction", "What Space does on the lead row."),
    ("header", "bool", "The header row over the columns is shown."),
    ("digit_keys", "bool", "Digit keys arrive as digit intents instead of type-ahead."),
    ("menu_on_click", "bool", "A plain click on a row asks for its menu, as a secondary click does."),
    (
        "item_keys",
        "$ui::contract::ItemKeys",
        "Who takes the arrow keys: the collection (moves the lead), the component around it, or a cursor of the collection's own.",
    ),
    ("marquee", "bool", "A drag on the background selects the rows it covers."),
    ("deletable", "bool", "Delete and Backspace at the lead report the items to delete."),
    ("hover_keys", "$ui::contract::HoverKeys", "The item keys the collection also takes while the pointer is over it."),
    ("drag_count", "$ui::runtime::env::Counted", "A row drag's preview reads this count word for the dragged items, one included."),
    (
        "drag_preview",
        "$ui::contract::RowPreview",
        "What a row drag shows: a badge by the pointer (default), its name inside the drop region, or nothing.",
    ),
    ("natural_height", "bool", "The collection takes its full content height and owns no scroll: for a short collection inside a scrolling page."),
    ("min_rows", "u16", "The collection is at least this many rows tall; rows it does not have count the row height."),
    ("max_rows", "u16", "The collection shows at most this many rows and scrolls the rest, inside a scrolling body too."),
    (
        "row_height",
        "$ui::contract::RowHeight",
        "How tall the rows are: text rows for a read-only display table, control-high rows for a list the user picks from.",
    ),
    ("notch", "$ui::contract::Notch", "The distance one wheel notch scrolls the rows."),
    ("middle_button", "$ui::contract::MiddleButton", "What a middle press does: pan or latched auto-scroll."),
    ("invert_middle", "bool", "Flip the direction of middle-button pan and auto-scroll."),
    ("command_click", "bool", "A Cmd/Ctrl click on an item is a command (`CollectionEvent::CommandClick`), not a pick."),
    (
        "current",
        "::core::option::Option<impl ::core::marker::Send + ::core::marker::Sync + 'static>",
        "The key of the current item, which shows the current mark and reports itself as the current one of its set.",
    ),
    (
        "current_keys",
        "::std::vec::Vec<impl ::core::marker::Send + ::core::marker::Sync + 'static>",
        "Several current items: each listed key shows the current mark and reports itself as a current one of its set.",
    ),
    ("drag_picture", "$ui::contract::DragPicture", "The picture an item drag shows by the pointer, mapped from the row drag (`RowPreview::Item`)."),
    (
        "picks_beside_current",
        "bool",
        "The selection is a pick beside the current item: a plain click empties it, modified clicks pick without moving the lead.",
    ),
    (
        "thumb_modified_picks",
        "bool",
        "A click with modifiers on a row's thumbnail picks as on the row; off, it is left to the thumbnail's own command.",
    ),
    ("primary_picks", "bool", "Whether only a primary click picks an item, leaving secondary and middle clicks to menus or panning."),
    (
        "menu_moves_lead",
        "bool",
        "Whether a secondary click moves the lead to the item whose menu it opens; off, only a primary press moves the lead.",
    ),
];

/// The `ContainerProps` builders a `#[container]` field forwards: the ones a collection or container takes from its
/// caller under the builder's own name. A new `ContainerProps` builder of that kind is added here. Builders whose name
/// a component writes itself (`label`, `header`, `footer`, `scroll`) stay off the list.
const CONTAINER: &[Forwarded] = &[
    ("command_scope", "$ui::runtime::commands::CommandScope", "Commands of `scope` reach the component while focus is in it."),
    ("surface", "$ui::style::SurfaceKind", "The surface painted behind the body."),
    ("framed_surface", "$ui::style::SurfaceKind", "The surface's fill and ink inside the theme's frame, without changing the body's layout."),
    ("pad", "$ui::contract::Pad", "The padding tier between the edge and the content."),
    ("live", "$ui::contract::Politeness", "The body is a live region announced with this politeness."),
    ("end", "$ui::contract::EndRegion", "The region at the line's end edge, outside the body scroll."),
    ("position", "$ui::contract::SetPosition", "The component's place in its set, for assistive technology."),
    ("collection_body", "", "The body holds one collection that owns the scroll: a layer's own body scroll is off."),
    ("fit_rank", "u8", "A member of a shrinking row that leaves it whole, lowest rank first, when the row is short."),
    ("fallback_collection", "egui::Id", "The collection that receives move intents left unused by a focused control in this region."),
    ("least_width", "$ui::contract::LeastWidth", "The least width of the content, from a size role."),
];

/// The builders a `#[container(a, b)]` field names; a bare `#[collection]` or `#[container]` forwards them all.
fn forwarded_names(attr: &Attribute) -> syn::Result<Option<Vec<syn::Path>>> {
    match &attr.meta {
        Meta::Path(_) => Ok(None),
        Meta::List(_) => {
            Ok(Some(attr.parse_args_with(syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated)?.into_iter().collect()))
        }
        Meta::NameValue(_) => Err(syn::Error::new_spanned(attr, "name the builders in parentheses: `#[container(command_scope)]`")),
    }
}

fn forwarders(k: &TokenStream, field: &Field, attr: &Attribute, owner: &str, list: &[Forwarded]) -> syn::Result<Vec<TokenStream>> {
    let Some(field_name) = &field.ident else {
        return Err(syn::Error::new_spanned(field, "`#[collection]` and `#[container]` need a named field"));
    };
    let only = forwarded_names(attr)?;
    if !is_named(&field.ty, owner) {
        return Err(syn::Error::new_spanned(
            &field.ty,
            format!("`#[{}]` is for a field of type `{owner}`", attr.path().get_ident().map_or_else(String::new, ToString::to_string)),
        ));
    }
    if let Some(only) = &only
        && let Some(unknown) = only.iter().find(|name| !list.iter().any(|(listed, ..)| name.is_ident(listed)))
    {
        return Err(syn::Error::new_spanned(unknown, format!("`{owner}` forwards no builder of this name")));
    }
    list.iter()
        .filter(|(name, ..)| only.as_ref().is_none_or(|only| only.iter().any(|picked| picked.is_ident(name))))
        .map(|(name, ty, doc)| {
            let name = Ident::new(name, field_name.span());
            if ty.is_empty() {
                return Ok(quote! {
                    #[doc = #doc]
                    #[must_use]
                    pub fn #name(mut self) -> Self {
                        self.#field_name = self.#field_name.#name();
                        self
                    }
                });
            }
            let ty: Type = syn::parse_str(&ty.replace("$ui", &k.to_string()))?;
            Ok(quote! {
                #[doc = #doc]
                #[must_use]
                pub fn #name(mut self, value: #ty) -> Self {
                    self.#field_name = self.#field_name.#name(value);
                    self
                }
            })
        })
        .collect()
}

pub(crate) fn derive(input: TokenStream) -> syn::Result<TokenStream> {
    let k = ui_crate();
    let input: DeriveInput = syn::parse2(input)?;
    let mut setters = Vec::new();
    for field in named_fields(&input, "Props")? {
        if let Some(attr) = field.attrs.iter().find(|attr| attr.path().is_ident("prop")) {
            setters.push(setter(&field, attr)?);
        }
        for attr in &field.attrs {
            if attr.path().is_ident("collection") {
                setters.extend(forwarders(&k, &field, attr, "CollectionProps", COLLECTION)?);
            } else if attr.path().is_ident("container") {
                setters.extend(forwarders(&k, &field, attr, "ContainerProps", CONTAINER)?);
            }
        }
    }
    let ident = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #ident #type_generics #where_clause {
            #(#setters)*
        }
    })
}
