//! `test/program-path`: a test that finds a program of its package only where Cargo compiled it.
//!
//! `env!("CARGO_BIN_EXE_my-tool")` is the path on the machine that compiled the test. CI runs tests from an archive on
//! another machine, where that file does not exist. nextest sets `NEXTEST_BIN_EXE_my-tool` for a running test, and newer
//! versions of Cargo and nextest set `CARGO_BIN_EXE_my-tool`. `craft_testkit::bin_path!("my-tool")` reads these first.
//!
//! The rule goes by names within one file. The path from the build is right as the fallback of a lookup, so a function
//! passes when it, or a function of the file that it calls, reads the variable of the same program, also by a constant of
//! the file with the name of the variable. So does a constant that such a function names.

use std::collections::HashSet;

use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{ImplItem, Item, Lit, TraitItem};

use super::{PROGRAM_PATH, Words, finding};
use crate::report::Finding;

/// The start of the variables that Cargo sets when it compiles a test, and newer versions also when it runs one.
const CARGO: &str = "CARGO_BIN_EXE_";
/// The start of the variables that nextest sets when it runs a test.
const NEXTEST: &str = "NEXTEST_BIN_EXE_";
/// The lookups of `craft_testkit::bin`, which take the path from the build as their fallback.
const LOOKUPS: [&str; 2] = ["resolve_binary", "resolve_binary_in"];

/// Whether a file with the source `src` can have a finding.
pub(super) fn applies(src: &str) -> bool {
    src.contains(CARGO)
}

/// The findings of a file. Cargo sets the variable only for test and benchmark targets, so other code has none.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut units = Units::default();
    units.visit_file(tree);
    let units = units.0;
    let mut findings = Vec::new();
    for unit in &units {
        let called = |other: &Unit| other.function.as_ref().is_some_and(|function| unit.names.contains(function));
        for (span, program) in &unit.compiled {
            let looks_up = |other: &Unit| other.looks_up(program) || units.iter().any(|key| other.asks_for(key, program));
            let found = looks_up(unit) || units.iter().any(|other| (called(other) || other.names_constant(unit)) && looks_up(other));
            if !found {
                let message = "this is the path of the program on the machine that compiled the test, and the test can run on another one; use \
                               `craft_testkit::bin_path!`, or read the variable of the run first";
                findings.push(finding(PROGRAM_PATH, *span, message.to_owned()));
            }
        }
    }
    findings
}

/// The name of a program, if known.
type Program = Option<String>;

/// Whether `programs` can hold `program`. One with an unknown name can be any program.
fn holds(programs: &HashSet<Program>, program: &Program) -> bool {
    programs.contains(program) || programs.contains(&None) || (program.is_none() && !programs.is_empty())
}

fn program_of(variable: &str, start: &str) -> Option<Program> {
    variable.strip_prefix(start).map(program)
}

fn program(name: &str) -> Program {
    (!name.is_empty() && !name.contains('{')).then(|| name.to_owned())
}

/// The program that a call of one of [`LOOKUPS`] with the arguments `args` finds: the first string in them, which is its
/// name or the variable of the build.
fn resolved(args: Option<&TokenTree>) -> Program {
    let Some(TokenTree::Group(args)) = args else { return None };
    let words = Words::of(args.stream());
    let first = words.strings.first()?;
    program(first.strip_prefix(CARGO).unwrap_or(first))
}

/// A function, or another item without functions of its own.
#[derive(Default)]
struct Unit {
    function: Option<String>,
    constant: Option<String>,
    names: HashSet<String>,
    /// The programs it looks up by their exact names through Cargo variables or resolvers.
    read: HashSet<Program>,
    /// The names it reads from nextest variables, which can spell `-` as `_`.
    nextest: HashSet<Program>,
    /// Where it takes the path of a program from the build.
    compiled: Vec<(Span, Program)>,
    /// The programs whose Cargo variables a string of it names.
    named: HashSet<Program>,
    /// The names in the arguments of its `var(..)` and `var_os(..)`.
    keys: HashSet<String>,
}

impl Unit {
    fn of(tokens: TokenStream) -> Self {
        let mut unit = Self::default();
        unit.add(tokens);
        unit
    }

    fn looks_up(&self, program: &Program) -> bool {
        holds(&self.read, program)
            || holds(&self.nextest, program)
            || program.as_ref().is_some_and(|name| name.contains('-') && self.nextest.contains(&Some(name.replace('-', "_"))))
    }

    fn names_constant(&self, other: &Self) -> bool {
        other.constant.as_ref().is_some_and(|constant| self.names.contains(constant))
    }

    /// Whether it reads the variable of `program` whose name the constant `key` holds.
    fn asks_for(&self, key: &Self, program: &Program) -> bool {
        key.constant.as_ref().is_some_and(|constant| self.keys.contains(constant)) && (holds(&key.named, program) || key.looks_up(program))
    }

    /// Reads tokens and not expressions, since the path can be in the arguments of any macro.
    fn add(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let program_at = |at: usize| match tokens.get(at) {
            Some(TokenTree::Group(group)) => Words::of(group.stream()).strings.iter().find_map(|text| program_of(text, CARGO)),
            _ => None,
        };
        let is_env = |name: &Ident| name == "env" || name == "option_env";
        // The arguments of `env!(..)` name a variable of the build.
        let of_build = |at: usize| {
            let before = at.checked_sub(2).and_then(|first| tokens.get(first..at));
            matches!(before, Some([TokenTree::Ident(name), TokenTree::Punct(mark)]) if is_env(name) && mark.as_char() == '!')
        };
        for (at, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Group(_) if of_build(at) => {}
                TokenTree::Group(group) => self.add(group.stream()),
                TokenTree::Literal(literal) => {
                    if let Lit::Str(text) = Lit::new(literal.clone()) {
                        self.named.extend(program_of(&text.value(), CARGO));
                        self.nextest.extend(text.value().strip_prefix(NEXTEST).filter(|name| !name.contains(char::is_whitespace)).map(program));
                    }
                }
                TokenTree::Ident(name) => {
                    if is_env(name) {
                        let is_macro = matches!(tokens.get(at + 1), Some(TokenTree::Punct(mark)) if mark.as_char() == '!');
                        let program = program_at(at + 2).filter(|_| is_macro);
                        self.compiled.extend(program.map(|program| (name.span(), program)));
                    } else if name == "var" || name == "var_os" {
                        self.read.extend(program_at(at + 1));
                        if let Some(TokenTree::Group(args)) = tokens.get(at + 1) {
                            self.keys.extend(Words::of(args.stream()).idents);
                        }
                    } else if LOOKUPS.iter().any(|lookup| name == lookup) {
                        self.read.insert(resolved(tokens.get(at + 1)));
                    }
                    self.names.insert(name.to_string());
                }
                TokenTree::Punct(_) => {}
            }
        }
    }
}

/// The functions and the other items of a file.
#[derive(Default)]
struct Units(Vec<Unit>);

impl<'ast> Visit<'ast> for Units {
    fn visit_item(&mut self, item: &'ast Item) {
        let (function, constant) = match item {
            Item::Mod(_) | Item::Impl(_) | Item::Trait(_) => return visit::visit_item(self, item),
            Item::Fn(f) => (Some(f.sig.ident.to_string()), None),
            Item::Const(c) => (None, Some(c.ident.to_string())),
            Item::Static(s) => (None, Some(s.ident.to_string())),
            _ => (None, None),
        };
        self.0.push(Unit { function, constant, ..Unit::of(item.to_token_stream()) });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let (function, constant) = match item {
            ImplItem::Fn(f) => (Some(f.sig.ident.to_string()), None),
            ImplItem::Const(c) => (None, Some(c.ident.to_string())),
            _ => (None, None),
        };
        self.0.push(Unit { function, constant, ..Unit::of(item.to_token_stream()) });
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let (function, constant) = match item {
            TraitItem::Fn(f) => (Some(f.sig.ident.to_string()), None),
            TraitItem::Const(c) => (None, Some(c.ident.to_string())),
            _ => (None, None),
        };
        self.0.push(Unit { function, constant, ..Unit::of(item.to_token_stream()) });
    }
}
