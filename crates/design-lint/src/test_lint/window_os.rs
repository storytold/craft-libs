//! `test/window-os`: a test of what windows do that leaves the operating system to the machine it is built on.

use std::collections::HashSet;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, ExprBinary, ExprMethodCall, Item, Macro, Pat, Signature};

use super::{Body, WINDOW_OS, finding, macro_args};
use crate::report::Finding;

/// What one function of test code does with windows.
pub(super) struct WindowUse {
    /// The function's name, and the type whose `impl` block holds it.
    name: String,
    owner: Option<String>,
    is_test: bool,
    /// What it calls, as [`Body`] writes it, without the names that only its parameters and locals have.
    calls: HashSet<String>,
    /// The names it uses that can be types.
    types: HashSet<String>,
    /// Each window driver it builds, and whether the driver takes the shell it runs on.
    drivers: Vec<(bool, Span)>,
    /// Whether it takes the build host's shell.
    host_shell: bool,
    /// Whether it describes a window that the runtime opens.
    opens: bool,
    /// Whether it reads a window's level, owner or visibility.
    reads: bool,
    /// Whether it names an operating system, or a `cfg` does so for it.
    system: bool,
}

impl WindowUse {
    pub(super) fn of(sig: &Signature, owner: Option<&str>, is_test: bool, cfg_system: bool, block: &Block, body: &Body) -> Self {
        let mut tokens = Tokens::default();
        tokens.add(sig.inputs.to_token_stream());
        tokens.add(block.to_token_stream());
        let mut code = Code::default();
        code.visit_signature(sig);
        code.visit_block(block);
        Self {
            name: sig.ident.to_string(),
            owner: owner.map(str::to_owned),
            is_test,
            calls: body.calls.iter().filter(|call| !code.bound.contains(*call) || code.free.contains(*call)).cloned().collect(),
            types: tokens.idents.iter().filter(|ident| ident.starts_with(char::is_uppercase)).cloned().collect(),
            drivers: tokens.drivers,
            host_shell: tokens.host_shell,
            opens: tokens.opens,
            reads: tokens.reads || code.reads,
            system: cfg_system || tokens.cfg_system || tokens.idents.iter().any(|ident| names_a_system(ident)),
        }
    }
}

/// The findings of a file whose functions of test code are `functions`: each driver that a test builds for the build
/// host's system, itself or through functions of the file, when these open a window and read what the system decides
/// about it, and none of them names a system.
pub(super) fn check(functions: &[WindowUse]) -> Vec<Finding> {
    let mut found = Vec::new();
    for test in functions.iter().filter(|function| function.is_test) {
        let run = reached(test, functions);
        if run.iter().any(|f| f.opens) && run.iter().any(|f| f.reads) && !run.iter().any(|f| f.system) {
            let host_shell = run.iter().any(|f| f.host_shell);
            let builds = run.iter().flat_map(|f| &f.drivers).filter(|(takes_shell, _)| host_shell || !takes_shell);
            found.extend(builds.map(|(_, span)| {
                finding(
                    WINDOW_OS,
                    *span,
                    "a test that reads a window's level, owner or visibility runs on the build host's system, and the systems \
                     differ in all three; give the shell a system, as in `ShellInfo::default().os(os).caps(Caps::native(os))`, and \
                     run the test for each of the three"
                        .to_owned(),
                )
            }));
        }
    }
    found
}

/// `test` and the functions of its file that it runs. A method counts when one of them names its type.
fn reached<'f>(test: &'f WindowUse, functions: &'f [WindowUse]) -> Vec<&'f WindowUse> {
    let mut run = vec![test];
    let mut left: Vec<&WindowUse> = functions.iter().filter(|function| !std::ptr::eq(*function, test)).collect();
    loop {
        let calls = |name: &str| run.iter().any(|f| f.calls.contains(name));
        let (more, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|callee| match &callee.owner {
            None => calls(&callee.name),
            Some(owner) => {
                calls(&format!("{owner}::{}", callee.name))
                    || (calls(&format!(".{}", callee.name)) && run.iter().any(|f| f.types.contains(owner) || f.owner.as_ref() == Some(owner)))
            }
        });
        if more.is_empty() {
            return run;
        }
        run.extend(more);
        left = rest;
    }
}

/// Whether an identifier names an operating system or a choice of one: `Os`, `os_of`, `target_os`, `linux_on`,
/// `on_windows`. The word `windows` alone is the plural of a window. A backend (`Backend::X11`) leaves the shell's system
/// as it is.
fn names_a_system(ident: &str) -> bool {
    let ident = ident.to_ascii_lowercase();
    ident == "os"
        || ident == "os_of"
        || ident.ends_with("_os")
        || ident == "on_windows"
        || ident.ends_with("_on_windows")
        || ident.split('_').any(|word| matches!(word, "mac" | "macos" | "linux" | "operatingsystem"))
}

/// What a function's tokens show, those in the arguments of its macros included.
#[derive(Default)]
struct Tokens {
    idents: HashSet<String>,
    /// Each `Windows::new`, `Windows::default` and `Windows::with`, and whether it takes the shell it runs on.
    drivers: Vec<(bool, Span)>,
    /// Whether the function takes the build host's shell: `ShellInfo::default` or `ShellInfo::current`.
    host_shell: bool,
    opens: bool,
    /// Whether the function reads `.window_level`, `.owner` or `.visible`.
    reads: bool,
    /// Whether a `cfg` in the function names `windows` or `unix`.
    cfg_system: bool,
}

/// Whether the arguments of a `cfg` name `windows` or `unix`.
pub(super) fn cfg_family(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|tree| match tree {
        TokenTree::Ident(ident) => ident == "windows" || ident == "unix",
        TokenTree::Group(group) => cfg_family(group.stream()),
        _ => false,
    })
}

impl Tokens {
    fn add(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let punct =
            |i: Option<usize>, c: char| i.and_then(|i| trees.get(i)).is_some_and(|tree| matches!(tree, TokenTree::Punct(p) if p.as_char() == c));
        for (i, tree) in trees.iter().enumerate() {
            let ident = match tree {
                TokenTree::Group(group) => {
                    self.add(group.stream());
                    continue;
                }
                TokenTree::Ident(ident) => ident,
                _ => continue,
            };
            let name = ident.to_string();
            let owner = match i.checked_sub(3).map(|at| &trees[at]) {
                Some(TokenTree::Ident(owner)) if punct(i.checked_sub(1), ':') && punct(i.checked_sub(2), ':') => owner.to_string(),
                _ => String::new(),
            };
            match (owner.as_str(), name.as_str()) {
                ("Windows", "new" | "default" | "with") => self.drivers.push((name == "with", ident.span())),
                ("ShellInfo", "default" | "current") => self.host_shell = true,
                ("Mount", "viewport" | "viewport_with")
                | ("Palette", "full_window")
                | (_, "WindowSpec" | "DocumentWindow" | "ViewportWindow" | "DockArea") => self.opens = true,
                (_, "window_level" | "owner" | "visible") if punct(i.checked_sub(1), '.') && !punct(i.checked_sub(2), '.') => {
                    let call = matches!(trees.get(i + 1), Some(TokenTree::Group(args)) if args.delimiter() == Delimiter::Parenthesis);
                    let set = punct(Some(i + 1), '=') && !punct(Some(i + 2), '=') && !punct(Some(i + 2), '>');
                    self.reads |= !call && !set;
                }
                (_, "cfg") => {
                    let args = if punct(Some(i + 1), '!') { i + 2 } else { i + 1 };
                    self.cfg_system |= matches!(trees.get(args), Some(TokenTree::Group(args)) if cfg_family(args.stream()));
                }
                _ => {}
            }
            self.idents.insert(name);
        }
    }
}

/// What the function's syntax tree shows.
#[derive(Default)]
struct Code {
    /// The names that parameters and locals take.
    bound: HashSet<String>,
    /// The names it uses before a parameter or local takes them, such as the helper in `let shown = shown(&out);`.
    free: HashSet<String>,
    /// Whether a pattern, a comparison, a `contains` or an assertion names `ViewportCommand::WindowLevel` or `::Visible`. A
    /// command that the function only sends is not read.
    reads: bool,
}

impl Code {
    fn commands(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (i, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Group(group) => {
                    let sent = |at| matches!(&trees[at], TokenTree::Ident(name) if *name == "send_viewport_cmd" || *name == "send_viewport_cmd_to");
                    if !i.checked_sub(1).is_some_and(sent) {
                        self.commands(group.stream());
                    }
                }
                TokenTree::Ident(name) if *name == "WindowLevel" || *name == "Visible" => {
                    self.reads |= i.checked_sub(3).is_some_and(|at| matches!(&trees[at], TokenTree::Ident(owner) if *owner == "ViewportCommand"));
                }
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Code {
    fn visit_item(&mut self, _: &'ast Item) {}

    // A value is read before its pattern takes a name.
    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(init) = &local.init {
            self.visit_local_init(init);
        }
        self.visit_pat(&local.pat);
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.visit_pat(&e.pat);
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(name) = e.path.get_ident().map(ToString::to_string).filter(|name| !self.bound.contains(name)) {
            self.free.insert(name);
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == "contains" {
            self.commands(e.args.to_token_stream());
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        self.commands(pat.to_token_stream());
        visit::visit_pat(self, pat);
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.bound.insert(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        if matches!(e.op, BinOp::Eq(_) | BinOp::Ne(_)) {
            self.commands(e.to_token_stream());
        }
        visit::visit_expr_binary(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let name = mac.path.segments.last().map(|segment| segment.ident.to_string()).unwrap_or_default();
        if name == "matches" || name.split('_').any(|word| word == "assert") {
            self.commands(mac.tokens.clone());
        }
        macro_args(mac).iter().for_each(|arg| Code::visit_expr(self, arg));
    }
}
