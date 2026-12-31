//! The part of `test/committed-text` about files that are compiled in: a fixture of a test, or a script or package file
//! that runs or is parsed on Linux, while a Windows checkout may give it CRLF.
//!
//! A test that gets other bytes on Windows than on Linux checks something else there. The files below `crates/*/tests` have
//! fixed line endings, and those in a `testdata` folder below `src` do not have them by themselves.

use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Ident, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Expr, Item, ItemMacro, Lit, Macro, Token};

use super::{COMMITTED_TEXT, Words, crate_of, finding, is_test_code};
use crate::harness::is_quoting;
use crate::report::Finding;
use crate::time_bounds::{item_attrs, normalize};

/// The folders whose files are fixtures.
const FIXTURES: [&str; 9] = ["fixture", "fixtures", "golden", "goldens", "snapshots", "test-data", "test_data", "testdata", "vectors"];
/// The extensions of files that Linux runs or parses: shell scripts, package repositories, and entries for `systemd` and
/// desktops.
const LINUX: [&str; 7] = ["desktop", "flatpakrepo", "install", "repo", "service", "sh", "sources"];

/// The findings of the file at `path`, each with the path of the file that it is about, as messages name it. `test`: the whole
/// file is test code. `converts` tells whether a checkout may change the line endings of the committed file at a path from
/// the workspace root. `declared`: a `mod` declaration of another file loads this one.
pub(super) fn check(tree: &syn::File, path: &Path, declared: bool, test: bool, converts: &dyn Fn(&Path) -> bool) -> Vec<(String, Finding)> {
    let mut includes = Includes { tree, path, declared, test, converts, findings: Vec::new() };
    includes.visit_file(tree);
    includes.findings
}

struct Includes<'a> {
    tree: &'a syn::File,
    path: &'a Path,
    declared: bool,
    test: bool,
    converts: &'a dyn Fn(&Path) -> bool,
    findings: Vec<(String, Finding)>,
}

impl Includes<'_> {
    /// Judges the file that `include_str!` or `include_bytes!` names in `tokens`.
    fn include(&mut self, tokens: TokenStream, span: Span) {
        let Some(file) = included(self.path, tokens) else { return };
        let extension = file.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
        let for_linux = LINUX.contains(&extension);
        let folders = file.parent().into_iter().flat_map(Path::components);
        // Rust sources keep Git's line endings on purpose.
        let fixture = self.test && extension != "rs" && folders.into_iter().any(|folder| FIXTURES.iter().any(|name| folder.as_os_str() == *name));
        if !(for_linux || fixture) || !(self.converts)(&file) {
            return;
        }
        let file = file.to_string_lossy().replace('\\', "/");
        let message = if for_linux {
            format!(
                "`{file}` is for Linux, and a program built from a Windows checkout has it with CRLF line endings; add `{file} text eol=lf` to \
                 .gitattributes"
            )
        } else {
            format!(
                "`{file}` is a fixture, and Git can change its line endings on Windows, so the test reads other bytes there; add `{file} -text` \
                 to .gitattributes"
            )
        };
        self.findings.push((file, finding(COMMITTED_TEXT, span, message)));
    }

    /// Reads the tokens of another macro, such as `assert_eq!`.
    fn tokens(&mut self, tokens: TokenStream) {
        // The place of an including macro's name, or none for a macro that only quotes its tokens, and whether its `!` has come.
        let mut name: Option<(Option<Span>, bool)> = None;
        for token in tokens {
            name = match (token, name) {
                (TokenTree::Ident(ident), _) if ident == "include_str" || ident == "include_bytes" => Some((Some(ident.span()), false)),
                (TokenTree::Ident(ident), _) => is_quoting(&ident).then_some((None, false)),
                (TokenTree::Punct(mark), Some((span, false))) if mark.as_char() == '!' => Some((span, true)),
                (TokenTree::Group(group), Some((span, true))) => {
                    if let Some(span) = span {
                        self.include(group.stream(), span);
                    }
                    None
                }
                (TokenTree::Group(group), _) => {
                    self.tokens(group.stream());
                    None
                }
                _ => None,
            };
        }
    }

    /// Whether something can expand the `macro_rules!` macro `name`: this file names it outside its definition, or another
    /// file can. The file that declares a module can use its macros with `#[macro_use]`. Nothing includes a file that only
    /// the definition of an unused macro names.
    fn can_expand(&self, item: &ItemMacro, name: &Ident) -> bool {
        // A module can have the name of a root too: `#[path = "support/lib.rs"] mod support;`.
        let root = !self.declared && self.path.file_name().is_some_and(|file| file == "lib.rs" || file == "main.rs");
        !root
            // Also `#[cfg_attr(feature = "suite", macro_export)]`.
            || item.attrs.iter().any(|attr| Words::of(attr.meta.to_token_stream()).has("macro_export"))
            || self.has_a_module_file(&self.tree.items)
            || Words::of(self.tree.to_token_stream()).has("include")
            || self.names(item, name)
    }

    /// Whether this file names the macro `name` outside its definition.
    fn names(&self, item: &ItemMacro, name: &Ident) -> bool {
        count(self.tree.to_token_stream(), name) > count(item.to_token_stream(), name)
    }

    /// Whether one of `items` or an item in their modules declares a module in another file, or can through a macro.
    fn has_a_module_file(&self, items: &[Item]) -> bool {
        items.iter().any(|item| match item {
            Item::Mod(module) => module.content.as_ref().is_none_or(|(_, items)| self.has_a_module_file(items)),
            // `macro_rules! modules { () => { mod child; }; }` with a `modules!();`, and `cfg_if!` around a `mod child;`.
            Item::Macro(item) => names_a_module_file(item.mac.tokens.clone()) && item.ident.as_ref().is_none_or(|name| self.names(item, name)),
            _ => false,
        })
    }
}

/// Whether tokens have a `mod` whose code is in another file: a `;`, or the end, comes before the braces of its code.
fn names_a_module_file(tokens: TokenStream) -> bool {
    let mut in_declaration = false;
    for token in tokens {
        match token {
            TokenTree::Group(group) => {
                if in_declaration && group.delimiter() == Delimiter::Brace {
                    in_declaration = false;
                }
                if names_a_module_file(group.stream()) {
                    return true;
                }
            }
            TokenTree::Punct(mark) if mark.as_char() == ';' && in_declaration => return true,
            TokenTree::Ident(word) if word == "mod" => in_declaration = true,
            _ => {}
        }
    }
    in_declaration
}

/// How often tokens name `name`.
fn count(tokens: TokenStream, name: &Ident) -> usize {
    let times = |token| match token {
        TokenTree::Ident(ident) => usize::from(ident == *name),
        TokenTree::Group(group) => count(group.stream(), name),
        _ => 0,
    };
    tokens.into_iter().map(times).sum()
}

/// The path from the workspace root of the file that `tokens` name in an including macro at `path`: a literal, or
/// `concat!(env!("CARGO_MANIFEST_DIR"), "..")`.
fn included(path: &Path, tokens: TokenStream) -> Option<PathBuf> {
    let text = |expr: &Expr| match expr {
        Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => Some(text.value()),
        _ => None,
    };
    let mut named = syn::parse::Parser::parse2(Punctuated::<Expr, Token![,]>::parse_terminated, tokens).ok()?.into_iter();
    let (Some(file), None) = (named.next(), named.next()) else { return None };
    let Expr::Macro(concat) = &file else { return Some(normalize(&path.parent()?.join(text(&file)?))) };
    if !concat.mac.path.is_ident("concat") {
        return None;
    }
    let parts = concat.mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated).ok()?;
    let mut parts = parts.iter();
    let Expr::Macro(folder) = parts.next()? else { return None };
    let of_crate = folder.mac.path.is_ident("env") && folder.mac.parse_body::<syn::LitStr>().is_ok_and(|name| name.value() == "CARGO_MANIFEST_DIR");
    let rest = parts.map(text).collect::<Option<String>>()?;
    of_crate.then(|| normalize(&crate_of(path).join(rest.trim_start_matches('/'))))
}

impl<'ast> Visit<'ast> for Includes<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = self.test;
        self.test |= is_test_code(item_attrs(item));
        visit::visit_item(self, item);
        self.test = outer;
    }

    fn visit_item_macro(&mut self, item: &'ast ItemMacro) {
        let words = Words::of(item.mac.tokens.clone());
        let includes = words.has("include_str") || words.has("include_bytes");
        if includes && item.ident.as_ref().is_none_or(|name| self.can_expand(item, name)) {
            visit::visit_item_macro(self, item);
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let Some(name) = mac.path.segments.last().map(|name| &name.ident) else { return };
        if name == "include_str" || name == "include_bytes" {
            self.include(mac.tokens.clone(), mac.span());
        } else if !is_quoting(name) {
            self.tokens(mac.tokens.clone());
        }
    }
}
