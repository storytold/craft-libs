//! Writes `docs/contract-api.md`: every public item of craft-behavior and of craft-ui's shared modules (the runtime,
//! style, primitives, contract, layout and test kit of craft-ui-contract, and the layout components of
//! craft-ui-widgets), with its path, its signature line and the first sentence of its doc comment.
//!
//! `cl cargo run -p craft-ui-gallery --bin contract-api` rewrites the file; with `--print` it writes the page to the
//! standard output and leaves the file alone. The `contract_api` trials of craft-ui-gallery compare the items of the
//! file with the items of the printed page. When a source is missing or cannot be read or parsed, the program names it,
//! writes no page and fails. It does the same for an impl with public members whose type it does not find.
//!
//! The sources are those of the workspace whose package `CARGO_MANIFEST_DIR` names while the program runs, as Cargo and
//! nextest set it. Without that variable they are those of the workspace that the program was built in.
//!
//! The sources are parsed with `syn`, following `mod`, `pub mod` and `pub use` from each crate root, so a re-export is
//! listed under the path it is public at. Items are listed under their `craft_ui::…` path: the craft-ui facade
//! re-exports each module of the crates it is built from under the same name, so `craft_ui::runtime` is
//! `craft_ui_contract::runtime`. Setters that `#[derive(Props)]` writes and impls written by other derives have no
//! source to parse; the item's own docs and `Props` list them. Types that a macro call or an included file declares,
//! such as `craft_ui::layout_components::Stack`, have none either, so neither they nor their methods are listed.

use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use syn::{Attribute, Expr, ImplItem, Item, ItemUse, Lit, Meta, TraitItem, UseTree, Visibility};

const OUTPUT: &str = "docs/contract-api.md";

/// The crates listed, each with the path it is listed under and its root source file. craft-ui-contract is listed as
/// `craft_ui`, the facade path of its modules.
const CRATES: [(&str, &str); 2] = [("craft_behavior", "crates/behavior/src/lib.rs"), ("craft_ui", "crates/ui-contract/src/lib.rs")];
/// The one shared module craft-ui-contract does not hold, and its source.
const LAYOUT_COMPONENTS: (&str, &str) = ("layout_components", "crates/ui-widgets/src/layout_components/mod.rs");
/// The crates the craft-ui facade re-exports: a path into any of them names the same item under `craft_ui`.
const UI_CRATES: [&str; 6] = ["craft_ui_contract", "craft_ui_widgets", "craft_ui_panels", "craft_ui_canvas", "craft_ui_patterns", "craft_ui_shell"];
/// The modules of `craft_ui` listed; the components, panels, canvas, patterns and shell are not shared contract.
const SHARED_UI_MODULES: [&str; 7] = ["contract", "layout", "layout_components", "primitives", "runtime", "style", "testing"];

/// The depth at which following a chain of re-exports stops.
const CHAIN_LIMIT: usize = 8;

#[derive(Clone)]
struct Member {
    signature: String,
    doc: String,
}

#[derive(Clone)]
struct Def {
    name: String,
    /// The line shown for the item: `pub struct Name<..>`, `pub fn name(..) -> ..`.
    signature: String,
    doc: String,
    public: bool,
    /// Declared without a visibility, so only its module and the modules below it see it.
    private: bool,
    /// `#[doc(hidden)]`: kept so a re-export of it resolves, never listed.
    hidden: bool,
    members: Vec<Member>,
    is_type: bool,
}

struct Reexport {
    alias: String,
    /// The absolute path, or `None` when it leaves the parsed crates.
    target: Option<Vec<String>>,
    /// The path as written, for an external re-export.
    written: String,
    glob: bool,
    /// A `#[doc(hidden)]` re-export: followed to resolve names, never listed.
    hidden: bool,
}

/// One name, or one glob, of a `use` declaration, public or not: followed to find the type of an impl.
struct Import {
    alias: String,
    /// The path as written.
    path: Vec<String>,
    glob: bool,
    /// Declared without a visibility, so only its module and the modules below it see it.
    private: bool,
}

struct Module {
    doc: String,
    /// Declared `pub mod` all the way from the crate root.
    reachable: bool,
    defs: Vec<Def>,
    reexports: Vec<Reexport>,
    imports: Vec<Import>,
    /// Each module declared here, also one marked `#[doc(hidden)]`, which is not read, and whether it is private.
    submodules: BTreeMap<String, bool>,
    /// The names in the macro calls of the module, which may declare types that the parser does not see.
    called: BTreeSet<String>,
    /// The module includes another file, which may declare any type.
    includes: bool,
    children: Vec<String>,
}

struct Impl {
    /// The path of the type as the impl writes it.
    type_path: Vec<String>,
    module: String,
    members: Vec<Member>,
}

#[derive(Default)]
struct Tree {
    modules: BTreeMap<String, Module>,
    impls: Vec<Impl>,
    /// Exported macros, by crate root.
    macros: Vec<(String, Def)>,
    /// A message for each source that is missing or that cannot be read or parsed, and for each impl with public members
    /// whose type is not found.
    unread: Vec<String>,
}

/// The folder two levels above the package folder, which `CARGO_MANIFEST_DIR` names.
fn workspace_root() -> PathBuf {
    let package = std::env::var_os("CARGO_MANIFEST_DIR").filter(|folder| !folder.is_empty());
    package.map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from).join("../..")
}

/// The text of the doc comment's lines, trimmed.
fn doc_lines(attrs: &[Attribute]) -> Vec<String> {
    let mut lines = Vec::new();
    for attr in attrs {
        if !attr.path().is_ident("doc") {
            continue;
        }
        if let Meta::NameValue(pair) = &attr.meta
            && let Expr::Lit(literal) = &pair.value
            && let Lit::Str(text) = &literal.lit
        {
            lines.push(text.value().trim().to_owned());
        }
    }
    lines
}

/// The words a doc line may end with without ending its sentence.
const ABBREVIATIONS: [&str; 6] = ["e.g.", "i.e.", "cf.", "vs.", "etc.", "approx."];

/// Where `line`'s first sentence ends: just past a full stop, question or exclamation mark that ends the line or that
/// a space and a capital letter follow, and never inside `e.g.` and the other short forms above it.
fn sentence_end(line: &str) -> Option<usize> {
    for (index, character) in line.char_indices() {
        if !matches!(character, '.' | '!' | '?') {
            continue;
        }
        // A run of dots is an ellipsis inside the sentence, not its end: "the run (LRI ... PDI) for ...".
        if line[..index].ends_with('.') {
            continue;
        }
        let after = index + character.len_utf8();
        let rest = &line[after..];
        let ends = match rest.chars().next() {
            None => true,
            Some(' ') => rest[1..].chars().next().is_some_and(char::is_uppercase),
            Some(_) => false,
        };
        if ends && !ABBREVIATIONS.iter().any(|short| line[..after].ends_with(short)) {
            return Some(after);
        }
    }
    None
}

/// The summary shown for an item: the first sentence of its doc comment's first paragraph. Source doc comments are
/// wrapped by hand, so the sentence starts on the first line and may continue on the next ones: the summary carries
/// them until the sentence ends inside a line, and stops at a colon that introduces a list below.
fn doc_summary(attrs: &[Attribute]) -> String {
    let mut summary = String::new();
    let paragraph = doc_lines(attrs).into_iter().skip_while(String::is_empty).take_while(|line| !line.is_empty());
    for line in paragraph {
        if !summary.is_empty() {
            summary.push(' ');
        }
        match sentence_end(&line) {
            Some(end) => {
                summary.push_str(&line[..end]);
                break;
            }
            None if line.ends_with(':') => {
                summary.push_str(&line);
                break;
            }
            None => summary.push_str(&line),
        }
    }
    drop_rustdoc_links(&summary)
}

/// Keep the label of a Rustdoc link to a local item without emitting its source-level path as a URL.
/// This generated file has no separate page for `Self::` or a workspace crate's item path.
fn drop_rustdoc_links(summary: &str) -> String {
    let mut out = String::with_capacity(summary.len());
    let mut rest = summary;
    while let Some(at) = rest.find("](") {
        let start = at + 2;
        let Some(end) = rest[start..].find(')') else { break };
        let end = start + end;
        let target = &rest[start..end];
        let local_crate = target.starts_with("craft_")
            && target.contains("::")
            && target.split("::").all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if target.starts_with("Self::") || local_crate {
            out.push_str(&rest[..=at]);
        } else {
            out.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Whether the item is marked `#[doc(hidden)]`, also beside other entries of the list, or `#[cfg(test)]`. The text of a
/// doc comment or of an alias does not count.
fn is_hidden(attrs: &[Attribute]) -> bool {
    let names_hidden = |token: proc_macro2::TokenTree| matches!(token, proc_macro2::TokenTree::Ident(word) if word == "hidden");
    let marked =
        |attr: &Attribute| matches!(&attr.meta, Meta::List(list) if list.path.is_ident("doc") && list.tokens.clone().into_iter().any(names_hidden));
    attrs.iter().any(marked) || is_test_only(attrs)
}

/// Whether the item is marked `#[cfg(test)]`.
fn is_test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| matches!(&attr.meta, Meta::List(list) if list.path.is_ident("cfg") && list.tokens.to_string() == "test"))
}

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

/// Token text with the spacing of source code.
fn tidy(tokens: impl ToTokens) -> String {
    let mut text = tokens.to_token_stream().to_string();
    for (from, to) in [
        (" :: ", "::"),
        (" ::", "::"),
        (":: ", "::"),
        ("& mut ", "&mut "),
        ("& ", "&"),
        (" ,", ","),
        (" ;", ";"),
        ("< ", "<"),
        (" <", "<"),
        (" >", ">"),
        (" :", ":"),
        ("( ", "("),
        (" )", ")"),
        (" (", "("),
        ("->(", "-> ("),
        ("[ ", "["),
        (" ]", "]"),
        ("? ", "?"),
        (" . ", "."),
        (" !", "!"),
    ] {
        text = text.replace(from, to);
    }
    text.replace("> >", ">>").replace("pub(", "pub (")
}

fn fn_line(vis: &Visibility, sig: &syn::Signature) -> String {
    let prefix = if is_public(vis) { "pub " } else { "" };
    format!("{prefix}{}", tidy(sig))
}

fn generics_and_where(generics: &syn::Generics) -> String {
    let mut text = tidy(generics);
    if let Some(clause) = &generics.where_clause {
        let _ = write!(text, " {}", tidy(clause));
    }
    text
}

fn fields_summary(fields: &syn::Fields) -> String {
    match fields {
        syn::Fields::Named(named) => {
            let shown: Vec<String> = named
                .named
                .iter()
                .filter(|field| is_public(&field.vis))
                .map(|field| format!("pub {}: {}", field.ident.as_ref().map(ToString::to_string).unwrap_or_default(), tidy(&field.ty)))
                .collect();
            if shown.is_empty() { String::new() } else { format!(" {{ {} }}", shown.join(", ")) }
        }
        syn::Fields::Unnamed(unnamed) => {
            let shown: Vec<String> =
                unnamed.unnamed.iter().filter(|field| is_public(&field.vis)).map(|field| format!("pub {}", tidy(&field.ty))).collect();
            if shown.is_empty() { String::new() } else { format!("({})", shown.join(", ")) }
        }
        syn::Fields::Unit => String::new(),
    }
}

fn variant_line(variant: &syn::Variant) -> String {
    let name = variant.ident.to_string();
    match &variant.fields {
        syn::Fields::Unit => name,
        syn::Fields::Unnamed(unnamed) => format!("{name}({})", unnamed.unnamed.iter().map(|field| tidy(&field.ty)).collect::<Vec<_>>().join(", ")),
        syn::Fields::Named(named) => format!(
            "{name} {{ {} }}",
            named
                .named
                .iter()
                .map(|field| format!("{}: {}", field.ident.as_ref().map(ToString::to_string).unwrap_or_default(), tidy(&field.ty)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn def_of(item: &Item) -> Option<Def> {
    let (name, signature, doc, vis, members, is_type) = match item {
        Item::Fn(function) => {
            (function.sig.ident.to_string(), fn_line(&function.vis, &function.sig), doc_summary(&function.attrs), &function.vis, Vec::new(), false)
        }
        Item::Struct(item) => {
            let signature = format!("pub struct {}{}{}", item.ident, generics_and_where(&item.generics), fields_summary(&item.fields));
            (item.ident.to_string(), signature, doc_summary(&item.attrs), &item.vis, Vec::new(), true)
        }
        Item::Enum(item) => {
            let variants: Vec<String> = item.variants.iter().map(variant_line).collect();
            let signature = format!("pub enum {}{} {{ {} }}", item.ident, generics_and_where(&item.generics), variants.join(", "));
            (item.ident.to_string(), signature, doc_summary(&item.attrs), &item.vis, Vec::new(), true)
        }
        Item::Trait(item) => {
            let supers = if item.supertraits.is_empty() { String::new() } else { format!(": {}", tidy(&item.supertraits)) };
            let signature = format!("pub trait {}{}{}", item.ident, generics_and_where(&item.generics), supers);
            let members = item
                .items
                .iter()
                .filter_map(|member| match member {
                    TraitItem::Fn(function) => Some(Member { signature: tidy(&function.sig), doc: doc_summary(&function.attrs) }),
                    TraitItem::Type(assoc) => Some(Member { signature: format!("type {}", assoc.ident), doc: doc_summary(&assoc.attrs) }),
                    TraitItem::Const(assoc) => {
                        Some(Member { signature: format!("const {}: {}", assoc.ident, tidy(&assoc.ty)), doc: doc_summary(&assoc.attrs) })
                    }
                    _ => None,
                })
                .collect();
            (item.ident.to_string(), signature, doc_summary(&item.attrs), &item.vis, members, true)
        }
        Item::Type(item) => {
            let signature = format!("pub type {}{} = {}", item.ident, generics_and_where(&item.generics), tidy(&item.ty));
            (item.ident.to_string(), signature, doc_summary(&item.attrs), &item.vis, Vec::new(), true)
        }
        Item::Const(item) => {
            (item.ident.to_string(), format!("pub const {}: {}", item.ident, tidy(&item.ty)), doc_summary(&item.attrs), &item.vis, Vec::new(), false)
        }
        Item::Static(item) => {
            (item.ident.to_string(), format!("pub static {}: {}", item.ident, tidy(&item.ty)), doc_summary(&item.attrs), &item.vis, Vec::new(), false)
        }
        _ => return None,
    };
    let hidden = is_hidden(attrs_of(item));
    let private = matches!(vis, Visibility::Inherited);
    Some(Def { name, signature, doc, public: is_public(vis) && !hidden, private, hidden, members, is_type })
}

/// The flag types a `bitflags!` invocation declares: `pub struct Name: Bits { .. }` with its first doc line.
fn bitflags_defs(tokens: &proc_macro2::TokenStream) -> Vec<Def> {
    let mut defs = Vec::new();
    let mut doc = String::new();
    let mut previous: Option<proc_macro2::TokenTree> = None;
    let mut iter = tokens.clone().into_iter().peekable();
    let mut public = false;
    while let Some(token) = iter.next() {
        match &token {
            proc_macro2::TokenTree::Group(group)
                if previous.as_ref().is_some_and(|t| matches!(t, proc_macro2::TokenTree::Punct(p) if p.as_char() == '#')) =>
            {
                let text = group.stream().to_string();
                if doc.is_empty()
                    && let Some(rest) = text.strip_prefix("doc = \"")
                {
                    doc = rest.trim_end_matches('"').trim().to_owned();
                }
            }
            proc_macro2::TokenTree::Ident(ident) if ident == "pub" => public = true,
            proc_macro2::TokenTree::Ident(ident) if ident == "struct" => {
                if let Some(proc_macro2::TokenTree::Ident(name)) = iter.next() {
                    let mut bits = String::new();
                    if matches!(iter.peek(), Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == ':') {
                        iter.next();
                        if let Some(proc_macro2::TokenTree::Ident(ty)) = iter.next() {
                            bits = format!(": {ty}");
                        }
                    }
                    defs.push(Def {
                        name: name.to_string(),
                        signature: format!("pub struct {name}{bits} (flag set)"),
                        doc: std::mem::take(&mut doc),
                        public,
                        private: !public,
                        hidden: false,
                        members: Vec::new(),
                        is_type: true,
                    });
                    public = false;
                }
            }
            _ => {}
        }
        previous = Some(token);
    }
    defs
}

/// Adds each name in `tokens` to `names`, also those inside brackets.
fn names_in(tokens: proc_macro2::TokenStream, names: &mut BTreeSet<String>) {
    for token in tokens {
        match token {
            proc_macro2::TokenTree::Ident(name) => {
                names.insert(name.to_string());
            }
            proc_macro2::TokenTree::Group(group) => names_in(group.stream(), names),
            _ => {}
        }
    }
}

fn attrs_of(item: &Item) -> &[Attribute] {
    match item {
        Item::Fn(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Const(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        _ => &[],
    }
}

/// The name that the page lists the crate `name` under, or `None` for a crate that is not parsed.
fn listed_crate(name: &str) -> Option<&str> {
    if UI_CRATES.contains(&name) {
        return Some("craft_ui");
    }
    CRATES.iter().any(|(listed, _)| *listed == name).then_some(name)
}

/// Where `use` paths that start with `crate`, `self`, `super` or a sibling name start from.
fn absolute(path: &[String], here: &str, known: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let here_parts: Vec<String> = here.split("::").map(str::to_owned).collect();
    let (first, rest) = path.split_first()?;
    let mut base: Vec<String> = match first.as_str() {
        "crate" => here_parts.first().cloned().into_iter().collect(),
        "self" => here_parts,
        "super" => here_parts.get(..here_parts.len().saturating_sub(1))?.to_vec(),
        other if let Some(listed) = listed_crate(other) => vec![listed.to_owned()],
        _ => {
            let mut relative = here_parts.clone();
            relative.extend(path.iter().cloned());
            let parent = relative.get(..relative.len().saturating_sub(1)).map(|parent| parent.join("::")).unwrap_or_default();
            return (known(&relative.join("::")) || known(&parent)).then_some(relative);
        }
    };
    let mut rest = rest;
    // `super::super::x`
    while base.len() > 1 && rest.first().is_some_and(|segment| segment == "super") {
        base.pop();
        rest = rest.get(1..)?;
    }
    base.extend(rest.iter().cloned());
    Some(base)
}

fn collect_use(tree: &UseTree, prefix: &mut Vec<String>, found: &mut Vec<(Vec<String>, String, bool)>) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use(&path.tree, prefix, found);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let mut full = prefix.clone();
            let alias = name.ident.to_string();
            if alias == "self" {
                let last = full.last().cloned().unwrap_or_default();
                found.push((full, last, false));
            } else {
                full.push(alias.clone());
                found.push((full, alias, false));
            }
        }
        UseTree::Rename(rename) => {
            let mut full = prefix.clone();
            full.push(rename.ident.to_string());
            found.push((full, rename.rename.to_string(), false));
        }
        UseTree::Glob(_) => found.push((prefix.clone(), "*".to_owned(), true)),
        UseTree::Group(group) => {
            for inner in &group.items {
                collect_use(inner, prefix, found);
            }
        }
    }
}

/// A child module to walk: its name, the path that its `path` attribute names, whether it is public from the root and its
/// inline content with doc.
type PendingModule = (String, Option<PathBuf>, bool, Option<(String, Vec<Item>)>);

/// The value of a `#[path = "..."]` attribute.
fn declared_path(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().filter(|attr| attr.path().is_ident("path")).find_map(|attr| match &attr.meta {
        Meta::NameValue(pair) => match &pair.value {
            Expr::Lit(value) => match &value.lit {
                Lit::Str(text) => Some(text.value()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    })
}

/// The folder that holds the file at `path`.
fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

struct Walker<'a> {
    tree: &'a mut Tree,
}

impl Walker<'_> {
    /// Walks the source at `path`. The sources of its modules are in the folder `dir`.
    fn file(&mut self, path: &Path, dir: &Path, module: &str, reachable: bool) {
        let parsed = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))
            .and_then(|source| syn::parse_file(&source).map_err(|error| format!("cannot parse {}: {error}", path.display())));
        let file = match parsed {
            Ok(file) => file,
            Err(message) => {
                self.tree.unread.push(message);
                return;
            }
        };
        let doc = doc_summary(&file.attrs);
        self.items(&file.items, module, (dir, folder_of(path)), reachable, doc);
    }

    /// Walks the items of a module. Of the two folders, the first holds the sources of its modules, and the `path`
    /// attributes of its modules are relative to the second.
    fn items(&mut self, items: &[Item], module: &str, (dir, beside): (&Path, &Path), reachable: bool, doc: String) {
        let mut entry = Module {
            doc,
            reachable,
            defs: Vec::new(),
            reexports: Vec::new(),
            imports: Vec::new(),
            submodules: BTreeMap::new(),
            called: BTreeSet::new(),
            includes: false,
            children: Vec::new(),
        };
        let mut pending: Vec<PendingModule> = Vec::new();
        for item in items {
            if let Item::Mod(declared) = item
                && !is_test_only(&declared.attrs)
            {
                entry.submodules.insert(declared.ident.to_string(), matches!(declared.vis, Visibility::Inherited));
            }
            if is_hidden(attrs_of(item))
                && !matches!(
                    item,
                    Item::Use(_) | Item::Fn(_) | Item::Struct(_) | Item::Enum(_) | Item::Trait(_) | Item::Type(_) | Item::Const(_) | Item::Static(_)
                )
            {
                continue;
            }
            match item {
                Item::Mod(declared) => {
                    let name = declared.ident.to_string();
                    let public = is_public(&declared.vis);
                    entry.children.push(name.clone());
                    let inline = declared.content.as_ref().map(|(_, content)| content.clone());
                    let explicit = declared_path(&declared.attrs).map(|path| beside.join(path));
                    pending.push((name, explicit, reachable && public, inline.map(|content| (doc_summary(&declared.attrs), content))));
                }
                Item::Use(import) => Self::uses(import, &mut entry),
                Item::Impl(imp) if imp.trait_.is_none() => {
                    if let syn::Type::Path(path) = &*imp.self_ty {
                        let members = imp
                            .items
                            .iter()
                            .filter_map(|member| match member {
                                ImplItem::Fn(function) if is_public(&function.vis) && !is_hidden(&function.attrs) => {
                                    Some(Member { signature: fn_line(&function.vis, &function.sig), doc: doc_summary(&function.attrs) })
                                }
                                ImplItem::Const(constant) if is_public(&constant.vis) && !is_hidden(&constant.attrs) => Some(Member {
                                    signature: format!("pub const {}: {}", constant.ident, tidy(&constant.ty)),
                                    doc: doc_summary(&constant.attrs),
                                }),
                                _ => None,
                            })
                            .collect();
                        let type_path = path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
                        self.tree.impls.push(Impl { type_path, module: module.to_owned(), members });
                    }
                }
                Item::Macro(mac) if mac.mac.path.segments.last().is_some_and(|segment| segment.ident == "bitflags") => {
                    entry.defs.extend(bitflags_defs(&mac.mac.tokens));
                }
                Item::Macro(mac) if mac.attrs.iter().any(|attr| attr.path().is_ident("macro_export")) && mac.mac.path.is_ident("macro_rules") => {
                    if let Some(name) = &mac.ident {
                        let root = module.split("::").next().unwrap_or_default().to_owned();
                        let def = Def {
                            name: format!("{name}!"),
                            signature: format!("macro_rules! {name}"),
                            doc: doc_summary(&mac.attrs),
                            public: true,
                            private: false,
                            hidden: false,
                            members: Vec::new(),
                            is_type: false,
                        };
                        self.tree.macros.push((root, def));
                    }
                }
                Item::Macro(mac) if mac.mac.path.is_ident("include") => entry.includes = true,
                Item::Macro(mac) if !mac.mac.path.is_ident("macro_rules") => names_in(mac.mac.tokens.clone(), &mut entry.called),
                other => {
                    if let Some(def) = def_of(other) {
                        entry.defs.push(def);
                    }
                }
            }
        }
        self.tree.modules.insert(module.to_owned(), entry);
        for (name, explicit, reachable, inline) in pending {
            let child = format!("{module}::{name}");
            let below = dir.join(&name);
            if let Some((doc, content)) = inline {
                let below = explicit.unwrap_or(below);
                self.items(&content, &child, (&below, &below), reachable, doc);
                continue;
            }
            if let Some(path) = explicit {
                self.file(&path, folder_of(&path), &child, reachable);
                continue;
            }
            let flat = dir.join(format!("{name}.rs"));
            let nested = below.join("mod.rs");
            if flat.exists() {
                self.file(&flat, &below, &child, reachable);
            } else if nested.exists() {
                self.file(&nested, &below, &child, reachable);
            } else {
                self.tree.unread.push(format!("the module {child} has no source at {} or {}", flat.display(), nested.display()));
            }
        }
    }

    fn uses(import: &ItemUse, entry: &mut Module) {
        let hidden = is_hidden(&import.attrs);
        let private = matches!(import.vis, Visibility::Inherited);
        // A path that starts with `::` names another crate.
        let followed = import.leading_colon.is_none() && !is_test_only(&import.attrs);
        let mut found = Vec::new();
        collect_use(&import.tree, &mut Vec::new(), &mut found);
        for (path, alias, glob) in found {
            if followed {
                entry.imports.push(Import { alias: alias.clone(), path: path.clone(), glob, private });
            }
            if is_public(&import.vis) {
                let written = path.join("::");
                // The target resolves once every module is parsed.
                entry.reexports.push(Reexport { alias, target: Some(path), written, glob, hidden });
            }
        }
    }
}

/// The steps of a search for a name: the module that looks, the module it looks in and the name.
type Tried = BTreeSet<[String; 3]>;

impl Module {
    /// Whether the module declares a type or a module called `name`, a private one only when the code that looks is
    /// `inside` the module.
    fn declares(&self, name: &str, inside: bool) -> bool {
        self.defs.iter().any(|def| def.is_type && def.name == name && (inside || !def.private))
            || self.submodules.get(name).is_some_and(|private| inside || !private)
    }
}

impl Tree {
    fn resolve_targets(&mut self) {
        let declared: Vec<String> = self.modules.keys().cloned().collect();
        for key in declared.clone() {
            let known = |path: &str| declared.iter().any(|module| module == path);
            if let Some(module) = self.modules.get_mut(&key) {
                for export in &mut module.reexports {
                    let Some(path) = export.target.take() else { continue };
                    export.target = absolute(&path, &key, &known);
                }
            }
        }
    }

    /// Gives each type the members of its impls, which any module of the crate may hold. Adds a message for each impl with
    /// public members whose type is not found. A type without a parsed declaration takes none: one that a macro call or
    /// an included file may declare, or one in a module marked `#[doc(hidden)]`.
    fn attach_impls(&mut self) {
        let impls = std::mem::take(&mut self.impls);
        for imp in impls.into_iter().filter(|imp| !imp.members.is_empty()) {
            let Some((module, name)) = self.resolve(&imp.module, &imp.type_path, &mut BTreeSet::new()) else {
                self.unread.push(format!("the type {} of an impl in {} is not found", imp.type_path.join("::"), imp.module));
                continue;
            };
            if let Some(def) = self.modules.get_mut(&module).and_then(|module| module.defs.iter_mut().find(|def| def.is_type && def.name == name)) {
                def.members.extend(imp.members);
            }
        }
    }

    /// The module that declares the type or module that `path` names in the module `from`, and its name there.
    fn resolve(&self, from: &str, path: &[String], tried: &mut Tried) -> Option<(String, String)> {
        let (name, parents) = path.split_last()?;
        let module = self.module_at(from, parents, tried)?;
        self.home(from, &module, name, tried)
    }

    /// The module that `path` names in the module `from`, which is `from` itself for an empty path.
    fn module_at(&self, from: &str, path: &[String], tried: &mut Tried) -> Option<String> {
        let rooted = path.first().is_some_and(|first| matches!(first.as_str(), "crate" | "self" | "super") || listed_crate(first).is_some());
        let start = if rooted { 1 + path.iter().skip(1).take_while(|segment| *segment == "super").count() } else { 0 };
        let mut module = if rooted { absolute(&path[..start], from, &|_| false)?.join("::") } else { from.to_owned() };
        for segment in &path[start..] {
            // What lies below a module that is not read is not known.
            if !self.modules.contains_key(&module) {
                break;
            }
            let (parent, name) = self.home(from, &module, segment, tried)?;
            if !self.modules.get(&parent)?.submodules.contains_key(&name) {
                return None;
            }
            module = format!("{parent}::{name}");
        }
        Some(module)
    }

    /// The module that declares the type or module that code in the module `here` finds as `name` in `module`, and the
    /// name it has there. `tried` ends a circle of `use` declarations.
    fn home(&self, here: &str, module: &str, name: &str, tried: &mut Tried) -> Option<(String, String)> {
        let step = [here, module, name].map(str::to_owned);
        if !tried.insert(step.clone()) {
            return None;
        }
        let found = self.search(here, module, name, tried);
        if found.is_some() {
            tried.remove(&step);
        }
        found
    }

    /// The search of [`Self::home`]: the declarations of `module`, then the names it imports one by one, then its macro
    /// calls and included files, which may declare `name`, and last its globs.
    fn search(&self, here: &str, module: &str, name: &str, tried: &mut Tried) -> Option<(String, String)> {
        let place = (module.to_owned(), name.to_owned());
        let Some(entry) = self.modules.get(module) else { return Some(place) };
        let inside = here.strip_prefix(module).is_some_and(|below| below.is_empty() || below.starts_with("::"));
        if entry.declares(name, inside) {
            return Some(place);
        }
        let uses = || entry.imports.iter().filter(move |import| inside || !import.private);
        let mut imported = false;
        for import in uses().filter(|import| !import.glob && import.alias == name) {
            imported = true;
            if let Some(found) = self.resolve(module, &import.path, tried) {
                return Some(found);
            }
        }
        if !imported && (entry.includes || entry.called.contains(name)) {
            return Some(place);
        }
        let mut unparsed = None;
        for import in uses().filter(|import| import.glob) {
            let Some(from) = self.module_at(module, &import.path, tried) else { continue };
            let Some(found) = self.home(module, &from, name, tried) else { continue };
            if self.modules.get(&found.0).is_some_and(|entry| entry.declares(&found.1, true)) {
                return Some(found);
            }
            unparsed.get_or_insert(found);
        }
        unparsed
    }

    fn def(&self, module: &str, name: &str, depth: usize) -> Option<(String, &Def)> {
        let entry = self.modules.get(module)?;
        if let Some(def) = entry.defs.iter().find(|def| def.name == name) {
            return Some((module.to_owned(), def));
        }
        if depth >= CHAIN_LIMIT {
            return None;
        }
        for export in &entry.reexports {
            if export.glob {
                if let Some(target) = &export.target
                    && let Some(found) = self.def(&target.join("::"), name, depth + 1)
                {
                    return Some(found);
                }
                continue;
            }
            if export.alias == name
                && let Some(target) = &export.target
                && let Some((last, parent)) = target.split_last()
                && let Some(found) = self.def(&parent.join("::"), last, depth + 1)
            {
                return Some(found);
            }
        }
        None
    }

    /// The items a glob `use` of `module` brings in.
    fn glob_names(&self, module: &str, depth: usize) -> Vec<String> {
        let Some(entry) = self.modules.get(module) else { return Vec::new() };
        let mut names: Vec<String> = entry.defs.iter().filter(|def| def.public).map(|def| def.name.clone()).collect();
        if depth < CHAIN_LIMIT {
            for export in &entry.reexports {
                match (&export.target, export.glob) {
                    (Some(target), true) => names.extend(self.glob_names(&target.join("::"), depth + 1)),
                    (Some(_), false) => names.push(export.alias.clone()),
                    _ => {}
                }
            }
        }
        names
    }
}

fn describe(out: &mut String, path: &str, def: &Def) {
    let doc = if def.doc.is_empty() { String::new() } else { format!(" {}", def.doc) };
    let _ = writeln!(out, "- `{path}`: `{}`.{doc}", def.signature);
    for member in &def.members {
        let doc = if member.doc.is_empty() { String::new() } else { format!(" {}", member.doc) };
        let _ = writeln!(out, "  - `{}`.{doc}", member.signature);
    }
}

fn included(path: &str) -> bool {
    let mut parts = path.split("::");
    match (parts.next(), parts.next()) {
        (Some("craft_ui"), Some(top)) => SHARED_UI_MODULES.contains(&top),
        (Some("craft_ui"), None) | (Some("craft_behavior"), _) => true,
        _ => false,
    }
}

fn write_module(tree: &Tree, path: &str, out: &mut String) {
    let Some(module) = tree.modules.get(path) else { return };
    if !module.reachable {
        return;
    }
    let mut body = String::new();
    let mut defs: Vec<&Def> = module.defs.iter().filter(|def| def.public).collect();
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    for def in defs {
        describe(&mut body, &format!("{path}::{}", def.name), def);
    }
    let is_root = !path.contains("::");
    if is_root {
        let mut seen: Vec<&str> = Vec::new();
        for (root, def) in &tree.macros {
            if root == path && !def.name.starts_with("__") && !seen.contains(&def.name.as_str()) {
                seen.push(&def.name);
                describe(&mut body, &format!("{path}::{}", def.name), def);
            }
        }
    }
    let mut exports: Vec<(String, String)> = Vec::new();
    for export in module.reexports.iter().filter(|export| !export.hidden) {
        let Some(target) = &export.target else {
            if !export.glob {
                exports.push((
                    export.alias.clone(),
                    format!("- `{path}::{}`: re-export of `{}` (outside these crates).\n", export.alias, export.written),
                ));
            }
            continue;
        };
        let names = if export.glob { tree.glob_names(&target.join("::"), 0) } else { vec![export.alias.clone()] };
        for name in names {
            let source = if export.glob {
                Some((target.join("::"), name.as_str()))
            } else {
                target.split_last().map(|(last, parent)| (parent.join("::"), last.as_str()))
            };
            let Some((from, original)) = source else { continue };
            let mut text = String::new();
            match tree.def(&from, original, 0) {
                Some((_, def)) if def.hidden => {}
                Some((home, def)) => {
                    let public_home = tree.modules.get(&home).is_some_and(|home_module| home_module.reachable) && included(&home) && def.public;
                    if public_home && home != path {
                        let _ = writeln!(text, "- `{path}::{name}`: re-export of `{home}::{}`.", def.name);
                    } else {
                        let mut shown = def.clone();
                        shown.name.clone_from(&name);
                        describe(&mut text, &format!("{path}::{name}"), &shown);
                    }
                }
                None => {
                    let known_module = tree.modules.contains_key(&format!("{from}::{original}"));
                    if known_module {
                        let _ = writeln!(text, "- `{path}::{name}`: re-export of the module `{from}::{original}`.");
                    } else if !export.glob {
                        let _ = writeln!(text, "- `{path}::{name}`: re-export of `{from}::{original}` (defined outside these crates).");
                    }
                }
            }
            if !text.is_empty() {
                exports.push((name, text));
            }
        }
    }
    exports.sort_by(|a, b| a.0.cmp(&b.0));
    exports.dedup_by(|a, b| a.0 == b.0);
    for (_, text) in exports {
        body.push_str(&text);
    }
    if !body.is_empty() {
        let _ = writeln!(out, "## `{path}`\n");
        if !module.doc.is_empty() {
            let _ = writeln!(out, "{}\n", module.doc);
        }
        out.push_str(&body);
        out.push('\n');
    }
    let mut children = module.children.clone();
    children.sort();
    for child in children {
        let child_path = format!("{path}::{child}");
        if included(&child_path) {
            write_module(tree, &child_path, out);
        }
    }
}

/// The text of the page from the sources below `root`, or a message for each source that could not be used or, when each
/// one could, for each impl with public members whose type is not found.
fn listing(root: &Path) -> Result<String, Vec<String>> {
    let mut tree = Tree::default();
    for (name, file) in CRATES {
        let path = root.join(file);
        Walker { tree: &mut tree }.file(&path, folder_of(&path), name, true);
    }
    let (child, file) = LAYOUT_COMPONENTS;
    if let Some(ui) = tree.modules.get_mut("craft_ui") {
        ui.children.push(child.to_owned());
        ui.submodules.insert(child.to_owned(), false);
    }
    let path = root.join(file);
    Walker { tree: &mut tree }.file(&path, folder_of(&path), &format!("craft_ui::{child}"), true);
    if !tree.unread.is_empty() {
        return Err(tree.unread);
    }
    tree.resolve_targets();
    tree.attach_impls();
    if !tree.unread.is_empty() {
        return Err(tree.unread);
    }
    let mut out = String::new();
    out.push_str(
        "# Contract API\n\nGenerated by `cl cargo run -p craft-ui-gallery --bin contract-api`; do not edit. Every public item of\n\
         `craft_behavior` and of the shared modules of `craft_ui` (`contract`, `layout`, `layout_components`, `primitives`,\n\
         `runtime`, `style`, `testing` and the crate root), by public path, with its signature line and the first sentence\n\
         of its doc comment. Inherent methods and trait methods are indented under their type. Setters written by\n\
         `#[derive(Props)]` are not listed: each `#[prop]` field of a type is a setter of the same name.\n\n\
         craft-ui-contract defines every module listed here except `layout_components`, which craft-ui-widgets defines;\n\
         the craft-ui facade re-exports each under the same name. `craft_ui::testing` also re-exports the story helpers\n\
         of craft-ui-widgets, `testing::internals` of craft-ui-panels and the tool and canvas fixtures of\n\
         craft-ui-canvas, which are not listed.\n\n",
    );
    for (name, _) in CRATES {
        write_module(&tree, name, &mut out);
    }
    Ok(out)
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let print = match arguments.as_slice() {
        [] => false,
        [only] if only == "--print" => true,
        _ => {
            let _ = writeln!(std::io::stderr(), "contract-api takes no argument, or --print alone; it was given {arguments:?}");
            return ExitCode::FAILURE;
        }
    };
    let root = workspace_root();
    let text = match listing(&root) {
        Ok(text) => text,
        Err(messages) => {
            let _ = writeln!(std::io::stderr(), "no page is written:\n{}", messages.join("\n"));
            return ExitCode::FAILURE;
        }
    };
    let (target, written) = if print {
        let mut stdout = std::io::stdout().lock();
        ("the standard output", stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()))
    } else {
        (OUTPUT, fs::write(root.join(OUTPUT), text))
    };
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "cannot write {target}: {error}");
            ExitCode::FAILURE
        }
    }
}
