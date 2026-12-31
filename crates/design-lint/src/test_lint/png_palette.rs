//! `image/unchecked-palette`: a file decoded by a decoder that panics on a PNG palette that ends inside a color.

use std::rc::Rc;

use proc_macro2::Span;
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Arm, Block, Expr, ExprCall, ExprClosure, ExprForLoop, ExprIf, ExprLet, ExprMatch, ExprMethodCall, ExprPath, ExprWhile, Item, Local, Macro, Pat,
    Stmt, Token,
};

use super::shipped::{Imports, bare, bodies, bound_names, full_path, imported_in};
use super::{UNCHECKED_PALETTE, Words, evaluated_macro_args, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::stmt_attrs;

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    ["image::", "png::", "Pixmap"].iter().any(|name| src.contains(name))
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut findings = Vec::new();
    for body in bodies(tree) {
        let mut decodes = Decodes { imports: body.imports, checked: false, locals: Vec::new(), findings: Vec::new() };
        decodes.visit_block(body.block);
        findings.append(&mut decodes.findings);
    }
    findings
}

/// A reader of an encoded picture that has read no pixel yet.
#[derive(Clone, Copy)]
enum Reader {
    /// `image::ImageReader`, which expands palettes. `png`: the file can be a PNG or an ICO file.
    Image { png: bool },
    /// `png::Decoder`, or the reader that it gives. It expands palettes when its transformations say so.
    Png { expands: bool },
}

/// A local of the code read so far.
struct Held {
    name: String,
    reader: Option<Reader>,
    /// Whether it holds a closure that checks a palette.
    checks: bool,
}

struct Decodes {
    imports: Rc<Imports>,
    /// Whether the code read so far has checked a palette.
    checked: bool,
    /// The locals around the current code, the innermost last.
    locals: Vec<Held>,
    findings: Vec<Finding>,
}

impl Decodes {
    fn local(&self, path: &syn::Path) -> Option<&Held> {
        let name = path.get_ident()?;
        self.locals.iter().rfind(|held| *name == held.name)
    }

    fn report(&mut self, name: &str, span: Span) {
        if self.checked {
            return;
        }
        self.findings.push(finding(
            UNCHECKED_PALETTE,
            span,
            format!(
                "`{name}` panics on a PNG palette that ends inside a color; call `craft_png::check_palette` on the bytes earlier in this function"
            ),
        ));
    }

    /// The code names a function, with `args` when it calls it.
    fn named(&mut self, path: &syn::Path, args: Option<&Punctuated<Expr, Token![,]>>) {
        if self.local(path).is_some() {
            return;
        }
        let Some(name) = path.segments.last().map(|segment| &segment.ident) else { return };
        let path = full_path(path, &self.imports);
        if path.ends_with("check_palette") || path.ends_with("check_icon_palettes") {
            self.checked |= args.is_some();
            return;
        }
        let decodes = match path.as_str() {
            "image::load_from_memory"
            | "image::open"
            | "image::codecs::ico::IcoDecoder::new"
            | "image::codecs::png::PngDecoder::new"
            | "image::codecs::png::PngDecoder::with_limits" => true,
            "image::load_from_memory_with_format" | "image::load" => args.and_then(|args| args.iter().nth(1)).is_none_or(can_be_png),
            path => ["Pixmap::decode_png", "Pixmap::load_png"].iter().any(|call| path.ends_with(call)),
        };
        if decodes {
            self.report(&name.to_string(), name.span());
        }
    }

    /// The reader that a chain of calls such as `reader(left)?.decode()` starts from.
    fn reader(&self, expr: &Expr) -> Option<Reader> {
        let local = |path: &syn::Path| self.local(path).and_then(|held| held.reader);
        let (source, guesses) = source(expr);
        let reader = match source {
            Expr::Path(e) => local(&e.path),
            Expr::Call(call) => opened(call, &self.imports).or_else(|| match bare(&call.func) {
                Expr::Path(function) => local(&function.path),
                _ => None,
            }),
            _ => None,
        };
        match reader {
            Some(Reader::Image { png }) => Some(Reader::Image { png: png || guesses }),
            other => other,
        }
    }

    /// Adds the names of `pat` to the locals.
    fn bind(&mut self, pat: &Pat, value: Option<&Expr>, checks: bool) {
        let reader = value.and_then(|value| self.reader(value).or_else(|| opened_in(value, &self.imports)));
        self.locals.extend(bound_names(pat).into_iter().map(|name| Held { name: name.to_string(), reader, checks }));
    }

    /// Changes the reader of a local that `method` is called on.
    fn configure(&mut self, e: &ExprMethodCall) {
        let Expr::Path(local) = bare(&e.receiver) else { return };
        let Some(name) = local.path.get_ident() else { return };
        let Some(reader) = self.locals.iter_mut().rfind(|held| *name == held.name).and_then(|held| held.reader.as_mut()) else { return };
        match reader {
            Reader::Image { png } if e.method == "set_format" => *png = e.args.first().is_none_or(can_be_png),
            Reader::Png { expands } if e.method == "set_transformations" => {
                let words = Words::of(e.args.to_token_stream());
                *expands = ["EXPAND", "ALPHA", "normalize_to_color8"].iter().any(|word| words.has(word));
            }
            _ => {}
        }
    }

    /// Visits the closure with the current palette state and returns whether it adds a check.
    fn closure_checks(&mut self, e: &ExprClosure) -> bool {
        let (before, locals) = (self.checked, self.locals.len());
        for pat in &e.inputs {
            self.bind(pat, None, false);
        }
        visit::visit_expr_closure(self, e);
        self.locals.truncate(locals);
        std::mem::replace(&mut self.checked, before) && !before
    }
}

impl<'ast> Visit<'ast> for Decodes {
    // A function inside this one is read on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let (outer, locals) = (Rc::clone(&self.imports), self.locals.len());
        if let Some(imports) = imported_in(block, &outer) {
            self.imports = imports;
        }
        visit::visit_block(self, block);
        self.imports = outer;
        self.locals.truncate(locals);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let value = local.init.as_ref().map(|init| &*init.expr);
        // A closure held in a local counts as a check when the local is called.
        let checks = if let Some(Expr::Closure(closure)) = value.map(bare) {
            self.visit_pat(&local.pat);
            let checks = self.closure_checks(closure);
            if let Some((_, diverge)) = local.init.as_ref().and_then(|init| init.diverge.as_ref()) {
                self.visit_expr(diverge);
            }
            checks
        } else {
            visit::visit_local(self, local);
            false
        };
        self.bind(&local.pat, value, checks);
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        self.closure_checks(e);
    }

    fn visit_expr_let(&mut self, e: &'ast ExprLet) {
        visit::visit_expr_let(self, e);
        self.bind(&e.pat, Some(&e.expr), false);
    }

    // A check in one branch does not count in another one. It counts after the branches, as in `if is_icon { check(file)?; }`.
    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        let locals = self.locals.len();
        self.visit_expr(&e.cond);
        let before = self.checked;
        self.visit_block(&e.then_branch);
        self.locals.truncate(locals);
        if let Some((_, branch)) = &e.else_branch {
            let checked = std::mem::replace(&mut self.checked, before);
            self.visit_expr(branch);
            self.checked |= checked;
        }
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        let locals = self.locals.len();
        self.bind(&arm.pat, None, false);
        visit::visit_arm(self, arm);
        self.locals.truncate(locals);
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        let locals = self.locals.len();
        visit::visit_expr_while(self, e);
        self.locals.truncate(locals);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        let locals = self.locals.len();
        self.bind(&e.pat, None, false);
        self.visit_block(&e.body);
        self.locals.truncate(locals);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let (before, mut checked) = (self.checked, self.checked);
        for arm in &e.arms {
            self.checked = before;
            self.visit_arm(arm);
            checked |= self.checked;
        }
        self.checked = checked;
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Expr::Path(function) = &*e.func {
            self.named(&function.path, Some(&e.args));
            for arg in &e.args {
                self.visit_expr(arg);
            }
            self.checked |= self.local(&function.path).is_some_and(|held| held.checks);
        } else {
            visit::visit_expr_call(self, e);
        }
    }

    // Code also passes a function on as a value.
    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        self.named(&e.path, None);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, e);
        self.configure(e);
        let method = e.method.to_string();
        let reads_pixels = match self.reader(&e.receiver) {
            Some(Reader::Image { png }) => png && e.args.is_empty() && matches!(method.as_str(), "decode" | "into_decoder"),
            Some(Reader::Png { expands }) => {
                expands && matches!(method.as_str(), "next_frame" | "next_row" | "next_interlaced_row" | "read_row" | "read_remaining_scanlines")
            }
            None => false,
        };
        if reads_pixels {
            self.report(&method, e.method.span());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Decodes::visit_expr(self, &arg);
        }
    }
}

/// What a chain of method calls, fields and `?` starts from, and whether the chain takes the format from the bytes.
fn source(mut expr: &Expr) -> (&Expr, bool) {
    let mut guesses = false;
    loop {
        expr = match bare(expr) {
            Expr::MethodCall(e) => {
                guesses |= e.method == "with_guessed_format";
                &e.receiver
            }
            Expr::Field(e) => &e.base,
            other => return (other, guesses),
        };
    }
}

/// The reader that a call opens.
fn opened(call: &ExprCall, imports: &Imports) -> Option<Reader> {
    let Expr::Path(function) = bare(&call.func) else { return None };
    match full_path(&function.path, imports).as_str() {
        "image::ImageReader::new" | "image::ImageReader::open" => Some(Reader::Image { png: true }),
        "image::ImageReader::with_format" => Some(Reader::Image { png: call.args.iter().nth(1).is_none_or(can_be_png) }),
        "png::Decoder::new" | "png::Decoder::new_with_limits" | "png::Decoder::new_with_options" => Some(Reader::Png { expands: false }),
        _ => None,
    }
}

/// The first reader that the code of `expr` opens, as in a closure that returns one.
fn opened_in(expr: &Expr, imports: &Imports) -> Option<Reader> {
    struct Opens<'a> {
        imports: &'a Imports,
        found: Option<Reader>,
    }
    impl<'ast> Visit<'ast> for Opens<'_> {
        fn visit_expr_call(&mut self, e: &'ast ExprCall) {
            if self.found.is_none() {
                self.found = opened(e, self.imports);
            }
            visit::visit_expr_call(self, e);
        }
    }
    let mut opens = Opens { imports, found: None };
    opens.visit_expr(expr);
    opens.found
}

/// Whether a file of `format` can be a PNG or hold one: every value but a variant of `image::ImageFormat` such as
/// `ImageFormat::Bmp`.
fn can_be_png(format: &Expr) -> bool {
    let Expr::Path(e) = bare(format) else { return true };
    let mut names = e.path.segments.iter().rev().map(|segment| &segment.ident);
    let (Some(variant), Some(owner)) = (names.next(), names.next()) else { return true };
    owner != "ImageFormat" || variant == "Png" || variant == "Ico"
}
