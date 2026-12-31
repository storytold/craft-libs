//! `test/built-path`: a test that starts a binary of its package by the path on the computer that built the test.
//!
//! CI builds the tests on one computer and runs them from an archive on others, where that path does not exist.

use proc_macro2::{Ident, Literal, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{ImplItem, Item, Lit, TraitItem};

use super::{BUILT_PATH, finding, is_test_code};
use crate::harness::is_quoting;
use crate::report::Finding;
use crate::time_bounds::{impl_item_attrs, item_attrs};

/// The start of the variable that Cargo sets to a binary's path, when it compiles a test and when it runs one.
const CARGO: &str = "CARGO_BIN_EXE_";
/// The start of the variable that nextest sets when it runs a test.
const NEXTEST: &str = "NEXTEST_BIN_EXE_";

/// Whether a source file can have a finding.
pub(super) fn applies(src: &str) -> bool {
    src.contains(CARGO)
}

/// The findings of a file. `test`: the whole file is test code.
pub(super) fn check(tree: &syn::File, test: bool) -> Vec<Finding> {
    let mut items = TestItems { test, findings: Vec::new() };
    items.visit_file(tree);
    items.findings
}

/// The walk over the items of test code. Each function, constant or macro is read as a whole, with the items inside it.
struct TestItems {
    /// Whether the current node is test code.
    test: bool,
    findings: Vec<Finding>,
}

impl<'ast> Visit<'ast> for TestItems {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = self.test;
        self.test |= is_test_code(item_attrs(item));
        match item {
            Item::Mod(_) | Item::Impl(_) | Item::Trait(_) => visit::visit_item(self, item),
            item => self.read(item.to_token_stream()),
        }
        self.test = outer;
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let outer = self.test;
        self.test |= is_test_code(impl_item_attrs(item));
        self.read(item.to_token_stream());
        self.test = outer;
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        self.read(item.to_token_stream());
    }
}

impl TestItems {
    /// Reports the paths in `tokens`, one item, that no lookup at run time comes before.
    fn read(&mut self, tokens: TokenStream) {
        if !self.test {
            return;
        }
        let mut paths = Paths::default();
        paths.tokens(tokens, false);
        let Paths { built, looked_up, reads_variables } = paths;
        for (span, binary) in built {
            if reads_variables && looked_up.iter().any(|variable| variable.may_be(binary.as_deref())) {
                continue;
            }
            let binary = binary.as_deref().unwrap_or("name");
            self.findings.push(finding(
                BUILT_PATH,
                span,
                format!(
                    "this is the path of the binary on the computer that built the test; CI runs the tests from an archive on other computers, \
                     where it does not exist; call `craft_testkit::bin_path!(\"{binary}\")` in the test, which looks the path up when it runs"
                ),
            ));
        }
    }
}

/// Where one item gets the paths of binaries from. A binary has no name here when the code puts the name together.
#[derive(Default)]
struct Paths {
    /// Each `env!` or `option_env!` of a path, and its binary.
    built: Vec<(Span, Option<String>)>,
    /// The variables of binaries that the item names as text.
    looked_up: Vec<LookedUp>,
    /// Whether the item reads environment variables when it runs.
    reads_variables: bool,
}

/// A variable that has the path of a binary when a test runs.
struct LookedUp {
    binary: Option<String>,
    /// Whether nextest sets it. Nextest also has a variable with `_` for each `-` of the name, and Cargo does not.
    nextest: bool,
}

impl LookedUp {
    fn of(variable: &str) -> Option<Self> {
        let of = |start: &str, nextest| Some(Self { binary: named(variable.strip_prefix(start)?.to_owned()), nextest });
        of(NEXTEST, true).or_else(|| of(CARGO, false))
    }

    /// Whether the variable can be that of `built`. A name that is not known can be any.
    fn may_be(&self, built: Option<&str>) -> bool {
        let same = |(binary, built): (&str, &str)| binary == built || (self.nextest && binary == built.replace('-', "_"));
        self.binary.as_deref().zip(built).is_none_or(same)
    }
}

impl Paths {
    /// Reads `tokens`. `resolved`: they are the argument of `resolve_binary` that it takes as its last choice.
    fn tokens(&mut self, tokens: TokenStream, resolved: bool) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut rest = tokens.as_slice();
        while let Some((token, after)) = rest.split_first() {
            rest = after;
            match (token, after) {
                (TokenTree::Ident(name), [TokenTree::Punct(mark), TokenTree::Group(args), after @ ..]) if mark.as_char() == '!' => {
                    rest = after;
                    self.macro_call(name, args.stream(), resolved);
                }
                (TokenTree::Ident(name), [TokenTree::Group(args), after @ ..]) if name == "resolve_binary" || name == "resolve_binary_in" => {
                    rest = after;
                    let args: Vec<TokenTree> = args.stream().into_iter().collect();
                    for (place, arg) in args.split(is_comma).enumerate() {
                        self.tokens(arg.iter().cloned().collect(), place == 1);
                    }
                }
                // `command.env("CARGO_BIN_EXE_name", path)` sets a variable for another program.
                (TokenTree::Ident(name), [TokenTree::Group(args), after @ ..]) if name == "env" => {
                    rest = after;
                    let looked_up = self.looked_up.len();
                    self.tokens(args.stream(), resolved);
                    self.looked_up.truncate(looked_up);
                }
                (TokenTree::Ident(name), _) => self.reads_variables |= name == "var" || name == "var_os",
                (TokenTree::Group(group), _) => self.tokens(group.stream(), resolved),
                (TokenTree::Literal(literal), _) => self.looked_up.extend(text(literal).and_then(|text| LookedUp::of(&text))),
                (TokenTree::Punct(_), _) => {}
            }
        }
    }

    fn macro_call(&mut self, name: &Ident, args: TokenStream, resolved: bool) {
        if name == "env" || name == "option_env" {
            if let Some(binary) = built_binary(args).filter(|_| !resolved) {
                self.built.push((name.span(), binary));
            }
        } else if !is_quoting(name) {
            self.tokens(args, resolved);
        }
    }
}

/// The binary whose path `env!(args)` is: `"CARGO_BIN_EXE_name"`, or `concat!("CARGO_BIN_EXE_", $name)`, which has no name
/// here. `None` for another variable. The second argument of `env!` is an error message.
fn built_binary(args: TokenStream) -> Option<Option<String>> {
    args.into_iter().take_while(|token| !is_comma(token)).find_map(|token| match token {
        TokenTree::Literal(literal) => Some(named(text(&literal)?.strip_prefix(CARGO)?.to_owned())),
        TokenTree::Group(group) => built_binary(group.stream()).map(|_| None),
        _ => None,
    })
}

fn is_comma(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Punct(mark) if mark.as_char() == ',')
}

/// The value of a string literal.
fn text(literal: &Literal) -> Option<String> {
    match Lit::new(literal.clone()) {
        Lit::Str(text) => Some(text.value()),
        _ => None,
    }
}

/// `binary`, unless the code adds to it, as in `"CARGO_BIN_EXE_"` and `"CARGO_BIN_EXE_{name}"`.
fn named(binary: String) -> Option<String> {
    Some(binary).filter(|binary| !binary.is_empty() && !binary.contains('{'))
}
