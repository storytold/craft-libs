//! The functions of a file that ship, for the rules that read one function at a time.

use std::collections::HashMap;
use std::rc::Rc;

use syn::visit::{self, Visit};
use syn::{Block, Expr, ImplItemFn, Item, ItemFn, ItemMod, Pat, Signature, Stmt, TraitItemFn, UseTree};

use super::for_tests;
use crate::time_bounds::item_attrs;

/// The full path of each name that a `use` brings in.
pub(super) type Imports = HashMap<String, String>;

/// The body of a function.
pub(super) struct Body<'ast> {
    /// The signature of the function, with the types of its parameters.
    pub(super) sig: &'ast Signature,
    pub(super) block: &'ast Block,
    /// What the module and the blocks around it import.
    pub(super) imports: Rc<Imports>,
}

/// The bodies of the functions outside test code, in the order of the file. A function inside another one has an entry of
/// its own.
pub(super) fn bodies(tree: &syn::File) -> Vec<Body<'_>> {
    let mut functions = Functions { imports: Rc::new(imported(&tree.items)), bodies: Vec::new() };
    if !for_tests(&tree.attrs) {
        functions.visit_file(tree);
    }
    functions.bodies
}

struct Functions<'ast> {
    /// What the current module and the blocks around the current code import.
    imports: Rc<Imports>,
    bodies: Vec<Body<'ast>>,
}

impl<'ast> Functions<'ast> {
    fn add(&mut self, sig: &'ast Signature, block: &'ast Block) {
        self.bodies.push(Body { sig, block, imports: Rc::clone(&self.imports) });
    }
}

impl<'ast> Visit<'ast> for Functions<'ast> {
    fn visit_item(&mut self, item: &'ast Item) {
        if for_tests(item_attrs(item)) {
            return;
        }
        if let Item::Mod(ItemMod { content: Some((_, items)), .. }) = item {
            let outer = std::mem::replace(&mut self.imports, Rc::new(imported(items)));
            visit::visit_item(self, item);
            self.imports = outer;
        } else {
            visit::visit_item(self, item);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = Rc::clone(&self.imports);
        if let Some(imports) = imported_in(block, &outer) {
            self.imports = imports;
        }
        visit::visit_block(self, block);
        self.imports = outer;
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        self.add(&f.sig, &f.block);
        visit::visit_item_fn(self, f);
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        if !for_tests(&f.attrs) {
            self.add(&f.sig, &f.block);
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast TraitItemFn) {
        if !for_tests(&f.attrs) {
            if let Some(block) = &f.default {
                self.add(&f.sig, block);
            }
            visit::visit_trait_item_fn(self, f);
        }
    }
}

/// What the items of a module import outside test code.
fn imported(items: &[Item]) -> Imports {
    let mut imports = Imports::new();
    for item in items {
        if let Item::Use(item) = item
            && !for_tests(&item.attrs)
        {
            import(&item.tree, "", &mut imports);
        }
    }
    imports
}

/// What the code of `block` can name outside test code when `outer` is what the code around it can. `None`: the block
/// imports nothing.
pub(super) fn imported_in(block: &Block, outer: &Imports) -> Option<Rc<Imports>> {
    let mut imports = None;
    for stmt in &block.stmts {
        if let Stmt::Item(Item::Use(item)) = stmt
            && !for_tests(&item.attrs)
        {
            import(&item.tree, "", imports.get_or_insert_with(|| outer.clone()));
        }
    }
    imports.map(Rc::new)
}

fn import(tree: &UseTree, parent: &str, imports: &mut Imports) {
    let below = |name: &syn::Ident| if parent.is_empty() { name.to_string() } else { format!("{parent}::{name}") };
    match tree {
        UseTree::Path(p) => import(&p.tree, &below(&p.ident), imports),
        UseTree::Group(g) => g.items.iter().for_each(|tree| import(tree, parent, imports)),
        UseTree::Name(n) if n.ident == "self" => {
            let local = parent.rsplit("::").next().unwrap_or(parent);
            imports.insert(local.to_owned(), parent.to_owned());
        }
        UseTree::Name(n) => {
            imports.insert(n.ident.to_string(), below(&n.ident));
        }
        UseTree::Rename(r) => {
            let path = if r.ident == "self" { parent.to_owned() } else { below(&r.ident) };
            imports.insert(r.rename.to_string(), path);
        }
        UseTree::Glob(_) => {}
    }
}

/// `path` with its first name replaced by what `imports` has under it.
pub(super) fn full_path(path: &syn::Path, imports: &Imports) -> String {
    let mut names = path.segments.iter().map(|segment| segment.ident.to_string());
    let first = names.next().unwrap_or_default();
    let first = imports.get(&first).cloned().unwrap_or(first);
    names.fold(first, |path, name| format!("{path}::{name}"))
}

/// `expr` without the parentheses, `&`, `*` and `?` around it.
pub(super) fn bare(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Paren(e) => &e.expr,
            Expr::Group(e) => &e.expr,
            Expr::Reference(e) => &e.expr,
            Expr::Try(e) => &e.expr,
            Expr::Unary(e) if matches!(e.op, syn::UnOp::Deref(_)) => &e.expr,
            _ => return expr,
        };
    }
}

/// The names that a pattern binds.
pub(super) fn bound_names(pat: &Pat) -> Vec<&syn::Ident> {
    struct Names<'ast>(Vec<&'ast syn::Ident>);
    impl<'ast> Visit<'ast> for Names<'ast> {
        fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
            self.0.push(&pat.ident);
            visit::visit_pat_ident(self, pat);
        }
    }
    let mut names = Names(Vec::new());
    names.visit_pat(pat);
    names.0
}
