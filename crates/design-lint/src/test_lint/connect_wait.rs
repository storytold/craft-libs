//! `socket/unbounded-connect`: a connection to a Unix socket that can wait with no limit.

use std::rc::Rc;

use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprAssign, ExprForLoop, ExprIf, ExprMatch, ExprMethodCall, ExprPath, ExprWhile, Item, Local, Macro, Stmt, UseTree};

use super::shipped::{Imports, bare, bodies, bound_names, full_path, imported_in};
use super::{UNBOUNDED_CONNECT, Words, evaluated_macro_args, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::stmt_attrs;

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    src.contains("UnixStream") || (src.contains("connect_sync") && src.contains("interprocess"))
}

/// Whether an import or path in the file names the `interprocess` crate.
fn names_interprocess(tree: &syn::File) -> bool {
    #[derive(Default)]
    struct NamesInterprocess(bool);

    impl<'ast> Visit<'ast> for NamesInterprocess {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            self.0 |= path.segments.len() > 1 && path.segments.first().is_some_and(|segment| segment.ident == "interprocess");
            visit::visit_path(self, path);
        }

        fn visit_use_tree(&mut self, tree: &'ast UseTree) {
            match tree {
                UseTree::Path(path) => self.0 |= path.ident == "interprocess",
                UseTree::Name(name) => self.0 |= name.ident == "interprocess",
                UseTree::Rename(rename) => self.0 |= rename.ident == "interprocess",
                UseTree::Group(_) => visit::visit_use_tree(self, tree),
                UseTree::Glob(_) => {}
            }
        }

        fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
            self.0 |= item.ident == "interprocess";
        }
    }

    let mut names = NamesInterprocess::default();
    names.visit_file(tree);
    names.0
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut findings = Vec::new();
    let interprocess = names_interprocess(tree);
    for body in bodies(tree) {
        let mut connects = Connects { imports: body.imports, locals: Vec::new(), findings: Vec::new(), interprocess, value: Value::default() };
        connects.visit_block(body.block);
        findings.append(&mut connects.findings);
    }
    findings
}

/// What an expression can give.
#[derive(Clone, Copy, Default)]
struct Value {
    /// Options of `interprocess` that have a limit whichever way the code takes.
    limited: bool,
    /// The wait mode without a limit, on some way through the code.
    unbounded: bool,
}

impl Value {
    /// The value of code that leaves the function or the loop, so nothing connects with it.
    const NEVER: Self = Self { limited: true, unbounded: false };

    /// The value of code that takes one of two ways.
    fn or(self, other: Self) -> Self {
        Self { limited: self.limited && other.limited, unbounded: self.unbounded || other.unbounded }
    }
}

/// A local of the code read so far.
#[derive(Clone)]
struct Held {
    name: String,
    value: Value,
}

struct Connects {
    imports: Rc<Imports>,
    /// The locals around the current code, the innermost last.
    locals: Vec<Held>,
    findings: Vec<Finding>,
    /// Whether the file names the `interprocess` crate.
    interprocess: bool,
    /// The value of the expression just visited.
    value: Value,
}

impl Connects {
    /// What a path names: a local, or the wait mode of `interprocess` without a limit.
    fn named(&self, path: &syn::Path) -> Value {
        if let Some(held) = path.get_ident().and_then(|name| self.locals.iter().rfind(|held| *name == held.name)) {
            return held.value;
        }
        Value { limited: false, unbounded: full_path(path, &self.imports).rsplit("::").next() == Some("Unbounded") }
    }

    fn report(&mut self, name: &syn::Ident) {
        self.findings.push(finding(
            UNBOUNDED_CONNECT,
            name.span(),
            format!(
                "`{name}` waits with no limit on Linux while the server's queue is full; connect with `craft_unix_connect::connect_unix`, which \
                 has a time limit"
            ),
        ));
    }

    /// Reads the body of a loop, which may not run.
    fn body(&mut self, body: &Block) {
        let before = self.locals.clone();
        self.visit_block(body);
        self.join(&before);
    }

    /// Joins the locals of another way to the current code, which has the same ones at its start. A limit counts when both
    /// ways leave one.
    fn join(&mut self, other: &[Held]) {
        self.locals.truncate(other.len());
        for (held, other) in self.locals.iter_mut().zip(other) {
            held.value = held.value.or(other.value);
        }
    }
}

impl<'ast> Visit<'ast> for Connects {
    // A function inside this one is read on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.value = Value::default();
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
        self.value = match block.stmts.last() {
            Some(Stmt::Expr(_, None)) => self.value,
            Some(Stmt::Expr(Expr::Return(_) | Expr::Break(_) | Expr::Continue(_), Some(_))) => Value::NEVER,
            _ => Value::default(),
        };
        self.imports = outer;
        self.locals.truncate(locals);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        self.visit_pat(&local.pat);
        let mut value = Value::default();
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            value = self.value;
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
        }
        self.locals.extend(bound_names(&local.pat).into_iter().map(|name| Held { name: name.to_string(), value }));
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        let e = bare(e);
        self.value = Value::default();
        visit::visit_expr(self, e);
        self.value = match e {
            Expr::Block(_) | Expr::If(_) | Expr::Match(_) | Expr::MethodCall(_) => self.value,
            Expr::Path(e) => self.named(&e.path),
            Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) => Value::NEVER,
            _ => Value::default(),
        };
    }

    fn visit_expr_assign(&mut self, e: &'ast ExprAssign) {
        self.visit_expr(&e.left);
        self.visit_expr(&e.right);
        if let Expr::Path(local) = &*e.left
            && let Some(name) = local.path.get_ident()
            && let Some(held) = self.locals.iter_mut().rfind(|held| *name == held.name)
        {
            held.value = self.value;
        }
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.visit_expr(&e.cond);
        let before = self.locals.clone();
        self.visit_block(&e.then_branch);
        let then_value = std::mem::take(&mut self.value);
        let then = std::mem::replace(&mut self.locals, before);
        if let Some((_, branch)) = &e.else_branch {
            self.visit_expr(branch);
        }
        self.join(&then);
        self.value = self.value.or(then_value);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let before = self.locals.clone();
        let mut after: Option<Vec<Held>> = None;
        let mut value = Value::NEVER;
        for arm in &e.arms {
            self.locals.clone_from(&before);
            self.visit_arm(arm);
            value = value.or(self.value);
            if let Some(after) = &after {
                self.join(after);
            }
            after = Some(self.locals.clone());
        }
        self.value = value;
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.visit_expr(&e.cond);
        self.body(&e.body);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        self.body(&e.body);
    }

    // A call names the function by a path, and so does code that passes it on as a value.
    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        let path = full_path(&e.path, &self.imports);
        let connects = ["std::os::unix::net::UnixStream::connect", "std::os::unix::net::UnixStream::connect_addr"];
        if let Some(name) = e.path.segments.last()
            && connects.contains(&path.as_str())
        {
            self.report(&name.ident);
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        self.visit_expr(&e.receiver);
        let mut options = self.value;
        if self.interprocess && e.method == "connect_sync" && e.args.is_empty() && !options.limited {
            self.report(&e.method);
        }
        let mut unbounded = false;
        for arg in &e.args {
            self.visit_expr(arg);
            unbounded |= match bare(arg) {
                Expr::Block(_) | Expr::If(_) | Expr::Match(_) | Expr::Path(_) => self.value.unbounded,
                _ => Words::of(arg.to_token_stream()).has("Unbounded"),
            };
        }
        // The last `wait_mode` of a chain decides.
        if e.method == "wait_mode" {
            options.limited = !unbounded;
        }
        self.value = Value { unbounded: false, ..options };
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Connects::visit_expr(self, &arg);
        }
    }
}
