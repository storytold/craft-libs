//! `test/held-folder`: a file of a folder that the font store holds open, used through its path.

use std::collections::{HashMap, HashSet};

use proc_macro2::Span;
use quote::ToTokens as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Attribute, BinOp, Block, Expr, ExprCall, ExprMethodCall, FnArg, ImplItemFn, Item, ItemFn, Lit, Macro, Member, Pat, Signature, Stmt, Type, UseTree,
};

use super::ui_rules::bound_names;
use super::{HELD_FOLDER, Path, finding, is_test_attr, macro_args, peel};
use crate::report::Finding;

/// The types that hold a folder open.
const HOLDERS: [&str; 2] = ["Folder", "Dir"];
/// The functions that open the folder at the path they take first, and hold it.
const OPENS: [&str; 3] = ["open_folder", "open_or_create_folder", "open_stage"];
/// The methods of a `Result` or an `Option` that keep its value.
const KEEPS_VALUE: [&str; 7] = ["expect", "inspect_err", "map_err", "ok", "ok_or", "ok_or_else", "unwrap"];
/// The methods that give the same path in another form.
const SAME_PATH: [&str; 8] = ["as_os_str", "as_path", "as_ref", "borrow", "clone", "to_owned", "to_path_buf", "to_string"];
/// What the path of a local starts with when its literal leads out of a folder it is joined to, and what the joined path
/// then starts with. No other path starts so.
const OUT: &str = "../";
/// The methods of a path that look at the disk.
const PATH_READS: [&str; 10] =
    ["canonicalize", "exists", "is_dir", "is_file", "is_symlink", "metadata", "read_dir", "read_link", "symlink_metadata", "try_exists"];
/// The functions and methods that use the files of the folder they take, not only the folder.
const LISTS: [&str; 2] = ["read_dir", "remove_dir_all"];
/// The functions of `std::fs::File` that take a path.
const FILE_OPENS: [&str; 4] = ["create", "create_buffered", "create_new", "open"];
/// The most bytes of a path that the scan follows, as [`Scan::place`] writes it.
const MAX_PLACE: usize = 4096;

/// Whether the rule reads the file at `path`, from the workspace root: the font store's code, without the module that
/// implements the held folder.
pub(super) fn applies(path: &Path) -> bool {
    let store = path.starts_with("crates/font-store/src/store") || path == Path::new("crates/font-store/src/store.rs");
    let holder = path.starts_with("crates/font-store/src/store/folder") || path == Path::new("crates/font-store/src/store/folder.rs");
    store && !holder
}

/// The findings in the functions of a file that are not test code.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut file = FileItems::default();
    file.visit_file(tree);
    file.forget_shared_names();
    let mut calls: Calls = HashMap::new();
    for f in &file.functions {
        let params = f.sig.inputs.iter().filter(|arg| matches!(arg, FnArg::Typed(_))).count();
        // Of two functions with one name, a call does not tell which one it means.
        calls.entry(f.key()).and_modify(|uses| *uses = None).or_insert_with(|| Some(vec![Uses::default(); params]));
    }
    // Each pass can add uses that a function has through another one, and none takes one away.
    loop {
        let mut changed = false;
        let mut findings = Vec::new();
        for f in &file.functions {
            let mut scan = Scan::new(&file, &calls, f.sig);
            scan.visit_block(f.block);
            findings.append(&mut scan.findings);
            let uses = scan.uses;
            if let Some(Some(known)) = calls.get_mut(&f.key())
                && *known != uses
            {
                *known = uses;
                changed = true;
            }
        }
        if !changed {
            return findings;
        }
    }
}

/// What a function does through `std::fs` with a path that it takes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Uses {
    /// It uses what is at the path.
    itself: bool,
    /// It uses what is in the folder at the path.
    within: bool,
}

/// The uses of each parameter but `self`, by whether the function is in an `impl` and by its name; `None` for a name
/// that several functions have.
type Calls = HashMap<(bool, String), Option<Vec<Uses>>>;

struct Function<'t> {
    in_impl: bool,
    sig: &'t Signature,
    block: &'t Block,
}

impl Function<'_> {
    fn key(&self) -> (bool, String) {
        (self.in_impl, self.sig.ident.to_string())
    }
}

/// What a file declares that the scan of one function needs.
#[derive(Default)]
struct FileItems<'t> {
    functions: Vec<Function<'t>>,
    /// The struct fields that hold a folder.
    holders: HashSet<String>,
    /// The struct fields of other types.
    other_fields: HashSet<String>,
    /// The names that the file's imports give `std::fs`.
    fs: HashSet<String>,
    /// The functions of `std::fs` that the file imports, by the name they have in it.
    fs_functions: HashMap<String, String>,
    /// The names that the file's other imports have in it.
    other_imports: HashSet<String>,
}

impl FileItems<'_> {
    /// Forgets the field names and the imported names that have two meanings in the file: a use does not tell which one
    /// it means.
    fn forget_shared_names(&mut self) {
        self.holders.retain(|name| !self.other_fields.contains(name));
        self.fs.retain(|name| !self.other_imports.contains(name));
        self.fs_functions.retain(|name, _| !self.other_imports.contains(name));
    }

    fn import(&mut self, tree: &UseTree, parents: &[String]) {
        let mut add = |name: String, local: String| {
            let mut path: Vec<&str> = parents.iter().map(String::as_str).collect();
            if name != "self" {
                path.push(&name);
            }
            // `use std::fs::{self}` gives the name `fs`.
            let local = if local == "self" { path.last().map_or(local, |last| (*last).to_owned()) } else { local };
            match path[..] {
                ["std", "fs"] => _ = self.fs.insert(local),
                ["std", "fs", function] => _ = self.fs_functions.insert(local, function.to_owned()),
                _ => _ = self.other_imports.insert(local),
            }
        };
        match tree {
            UseTree::Name(n) => add(n.ident.to_string(), n.ident.to_string()),
            UseTree::Rename(r) => add(r.ident.to_string(), r.rename.to_string()),
            UseTree::Path(p) => {
                let parents: Vec<String> = parents.iter().cloned().chain([p.ident.to_string()]).collect();
                self.import(&p.tree, &parents);
            }
            UseTree::Group(g) => g.items.iter().for_each(|tree| self.import(tree, parents)),
            UseTree::Glob(_) => {}
        }
    }

    /// The function of `std::fs` or of `File` that a call's path names.
    fn fs_function(&self, path: &[String]) -> Option<String> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        match path[..] {
            ["std", "fs", function] => Some(function.to_owned()),
            [module, function] if self.fs.contains(module) => Some(function.to_owned()),
            [function] => self.fs_functions.get(function).cloned(),
            ["File", _] if self.other_imports.contains("File") => None,
            [ty, function] if self.fs_functions.get(ty).is_some_and(|ty| ty == "File") => {
                FILE_OPENS.contains(&function).then(|| format!("{ty}::{function}"))
            }
            [.., "File", function] if FILE_OPENS.contains(&function) => Some(format!("File::{function}")),
            _ => None,
        }
    }
}

impl<'ast> Visit<'ast> for FileItems<'ast> {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !is_test_code(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !is_test_code(&i.attrs) {
            visit::visit_item_impl(self, i);
        }
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if !is_test_code(&f.attrs) {
            self.functions.push(Function { in_impl: false, sig: &f.sig, block: &f.block });
            visit::visit_item_fn(self, f);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        if !is_test_code(&f.attrs) {
            self.functions.push(Function { in_impl: true, sig: &f.sig, block: &f.block });
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_item_struct(&mut self, s: &'ast syn::ItemStruct) {
        if !is_test_code(&s.attrs) {
            visit::visit_item_struct(self, s);
        }
    }

    fn visit_item_enum(&mut self, e: &'ast syn::ItemEnum) {
        if !is_test_code(&e.attrs) {
            visit::visit_item_enum(self, e);
        }
    }

    fn visit_variant(&mut self, v: &'ast syn::Variant) {
        if !is_test_code(&v.attrs) {
            visit::visit_variant(self, v);
        }
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        if let Some(name) = &field.ident
            && !is_test_code(&field.attrs)
        {
            let fields = if is_holder(&field.ty) { &mut self.holders } else { &mut self.other_fields };
            fields.insert(name.to_string());
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if !is_test_code(&item.attrs) {
            self.import(&item.tree, &[]);
        }
    }
}

fn is_test_code(attrs: &[Attribute]) -> bool {
    attrs.iter().any(is_test_attr)
}

/// Whether a type is `Folder` or `Dir`, or a reference to one.
fn is_holder(ty: &Type) -> bool {
    match ty {
        Type::Reference(r) => is_holder(&r.elem),
        Type::Path(p) => p.path.segments.last().is_some_and(|s| HOLDERS.iter().any(|name| s.ident == *name)),
        _ => false,
    }
}

fn segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

/// The last expression of a block, which is its value.
fn tail(block: &Block) -> Option<&Expr> {
    match block.stmts.last() {
        Some(Stmt::Expr(e, None)) => Some(e),
        _ => None,
    }
}

/// Whether a path is `Ok` or `Some`.
fn is_wrapper(path: &syn::Path) -> bool {
    path.segments.last().is_some_and(|s| s.ident == "Ok" || s.ident == "Some")
}

/// The expression whose value `e` has once `?`, `Ok(..)` and the methods of [`KEEPS_VALUE`] are taken off.
fn value(mut e: &Expr) -> &Expr {
    loop {
        e = match peel(e) {
            Expr::Try(t) => &t.expr,
            Expr::MethodCall(m) if KEEPS_VALUE.iter().any(|name| m.method == *name) => &m.receiver,
            Expr::Call(c) if c.args.len() == 1 && matches!(peel(&c.func), Expr::Path(p) if is_wrapper(&p.path)) => &c.args[0],
            e => return e,
        };
    }
}

/// The paths of the folders that `e` can open and hold: `Folder::hold(&path)?`, also as the value of an `if`, a `match`
/// or a block.
fn opened(e: &Expr) -> Vec<&Expr> {
    match value(e) {
        Expr::Call(c) => {
            let Expr::Path(p) = peel(&c.func) else { return Vec::new() };
            let path = segments(&p.path);
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let opens = matches!(path[..], [.., "Folder", "hold"] | [.., "Dir", "open"]) || path.last().is_some_and(|name| OPENS.contains(name));
            c.args.first().filter(|_| opens).into_iter().collect()
        }
        Expr::If(e) => {
            let other = e.else_branch.as_ref().map(|(_, other)| opened(other)).unwrap_or_default();
            tail(&e.then_branch).map(opened).unwrap_or_default().into_iter().chain(other).collect()
        }
        Expr::Block(e) => tail(&e.block).map(opened).unwrap_or_default(),
        Expr::Match(e) => {
            // `Ok(held) => held`, or `held => held?`.
            let gives_it = |arm: &syn::Arm| match (unwrapped(&arm.pat), value(&arm.body)) {
                (Pat::Ident(bound), Expr::Path(p)) => p.path.is_ident(&bound.ident),
                _ => false,
            };
            let given = if e.arms.iter().any(gives_it) { opened(&e.expr) } else { Vec::new() };
            given.into_iter().chain(e.arms.iter().flat_map(|arm| opened(&arm.body))).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether an expression ends with a `return`.
fn returns(e: &Expr) -> bool {
    match peel(e) {
        Expr::Return(_) => true,
        Expr::Block(e) => block_returns(&e.block),
        _ => false,
    }
}

fn block_returns(block: &Block) -> bool {
    matches!(block.stmts.last(), Some(Stmt::Expr(e, _)) if returns(e))
}

/// Whether a path is `Folder::ByPath` or `Folder::Missing`, a folder that is not held.
fn is_by_path(path: &syn::Path) -> bool {
    path.segments.last().is_some_and(|s| s.ident == "ByPath" || s.ident == "Missing")
}

/// Whether `e` is a call of a path that `is` is true of.
fn is_call(e: &Expr, is: fn(&syn::Path) -> bool) -> bool {
    matches!(value(e), Expr::Call(c) if matches!(peel(&c.func), Expr::Path(p) if is(&p.path)))
}

fn matches_by_path(pat: &Pat) -> bool {
    matches!(unwrapped(pat), Pat::TupleStruct(p) if is_by_path(&p.path))
}

/// The value that a condition without `&&` finds to be `Folder::ByPath`.
fn found_by_path(cond: &Expr) -> Option<Expr> {
    match peel(cond) {
        Expr::Let(e) => matches_by_path(&e.pat).then(|| (*e.expr).clone()),
        Expr::Macro(e) if e.mac.path.is_ident("matches") => {
            let mut args = macro_args(&e.mac).into_iter();
            let (found, pat) = (args.next()?, args.next()?);
            is_call(&pat, is_by_path).then_some(found)
        }
        _ => None,
    }
}

/// The part of a pattern that has the value itself: the pattern in `Ok(..)` or `Some(..)`, or the whole pattern.
fn unwrapped(pat: &Pat) -> &Pat {
    match pat {
        Pat::Type(p) => unwrapped(&p.pat),
        Pat::Paren(p) => unwrapped(&p.pat),
        Pat::Reference(p) => unwrapped(&p.pat),
        Pat::TupleStruct(p) if p.elems.len() == 1 && is_wrapper(&p.path) => unwrapped(&p.elems[0]),
        _ => pat,
    }
}

/// A folder held open.
#[derive(Clone, PartialEq)]
struct Held {
    /// Its path, as [`Scan::place`] writes it.
    place: String,
    /// The local that holds it, as [`Scan::place`] writes it.
    by: String,
    /// The number of scopes around that local.
    depth: usize,
    /// The local is a reference to what holds it, so moving the local does not move the holder.
    borrowed: bool,
}

/// The locals and the folders held at the end of a branch.
struct End {
    scopes: Vec<HashMap<String, String>>,
    held: Vec<Held>,
}

/// Follows the paths of one function.
///
/// A path is written as what it starts from and the names joined to it: `#3/ name` for `folder.join(name)`, where `#3` is
/// the local `folder`.
struct Scan<'a> {
    file: &'a FileItems<'a>,
    calls: &'a Calls,
    /// The path that each local has, by scope.
    scopes: Vec<HashMap<String, String>>,
    /// The number of locals so far.
    locals: usize,
    held: Vec<Held>,
    /// The holders that the branch being read found to be `Folder::ByPath`.
    by_path: Vec<String>,
    /// The locals that have the options to open a file with, as [`Scan::place`] writes them.
    options: HashSet<String>,
    /// The path of each parameter but `self`, and what the function does with it.
    params: Vec<String>,
    uses: Vec<Uses>,
    findings: Vec<Finding>,
}

impl<'a> Scan<'a> {
    fn new(file: &'a FileItems<'a>, calls: &'a Calls, sig: &Signature) -> Self {
        let mut scan = Self {
            file,
            calls,
            scopes: vec![HashMap::new()],
            locals: 0,
            held: Vec::new(),
            by_path: Vec::new(),
            options: HashSet::new(),
            params: Vec::new(),
            uses: Vec::new(),
            findings: Vec::new(),
        };
        for arg in &sig.inputs {
            if let FnArg::Typed(arg) = arg {
                let place = scan.param(&arg.pat, &arg.ty);
                scan.params.push(place);
                scan.uses.push(Uses::default());
            }
        }
        scan
    }

    /// Binds a parameter, and returns its path.
    fn param(&mut self, pat: &Pat, ty: &Type) -> String {
        let place = self.new_place();
        match unwrapped(pat) {
            Pat::Ident(p) => self.name(p.ident.to_string(), place.clone()),
            pat => self.shadow(pat),
        }
        if is_holder(ty) {
            let borrowed = matches!(ty, Type::Reference(_));
            self.held.push(Held { place: format!("{place}.path()"), by: place.clone(), depth: self.scopes.len(), borrowed });
        }
        place
    }

    fn new_place(&mut self) -> String {
        self.locals += 1;
        format!("#{}", self.locals)
    }

    fn name(&mut self, name: String, place: String) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, place);
        }
    }

    fn hold(&mut self, place: String, by: &str) {
        self.held.push(Held { place, by: by.to_owned(), depth: self.scopes.len(), borrowed: false });
    }

    /// Runs a walk whose locals end with it.
    fn scope(&mut self, walk: impl FnOnce(&mut Self)) {
        let depth = self.scopes.len();
        self.scopes.push(HashMap::new());
        walk(self);
        self.scopes.truncate(depth);
        self.held.retain(|held| held.depth <= depth);
    }

    /// Runs the walk of one branch, and returns its end. The next branch starts as this one did.
    fn branch(&mut self, by_path: Option<String>, walk: impl FnOnce(&mut Self)) -> End {
        let before = self.end();
        let known = self.by_path.len();
        self.by_path.extend(by_path);
        self.scope(walk);
        self.by_path.truncate(known);
        End { scopes: std::mem::replace(&mut self.scopes, before.scopes), held: std::mem::replace(&mut self.held, before.held) }
    }

    /// The locals and the folders held now.
    fn end(&self) -> End {
        End { scopes: self.scopes.clone(), held: self.held.clone() }
    }

    /// Goes on after branches from their `ends`, which leave out the branches that return. A folder that one of them
    /// stops holding counts as not held: a later condition can be the one that led there.
    fn join(&mut self, mut ends: Vec<End>) {
        if ends.is_empty() {
            return;
        }
        for depth in 0..self.scopes.len() {
            let names: Vec<String> = self.scopes[depth].keys().cloned().collect();
            for name in names {
                let mut places: Vec<String> = ends.iter().filter_map(|end| end.scopes[depth].get(&name).cloned()).collect();
                places.dedup();
                if let [place] = &places[..] {
                    self.scopes[depth].insert(name, place.clone());
                    continue;
                }
                // The branches gave the local different values. What it holds is any of the folders they opened for it.
                let place = self.new_place();
                for end in &mut ends {
                    let Some(old) = end.scopes[depth].get(&name) else { continue };
                    for held in end.held.iter_mut().filter(|held| held.by == *old) {
                        if held.place == format!("{old}.path()") {
                            held.place = format!("{place}.path()");
                        }
                        held.by.clone_from(&place);
                    }
                }
                self.scopes[depth].insert(name, place);
            }
        }
        let opened = ends.iter().flat_map(|end| &end.held).filter(|held| !self.held.contains(held)).cloned();
        let kept = self.held.iter().filter(|held| ends.iter().all(|end| end.held.contains(held))).cloned();
        self.held = kept.chain(opened).collect();
    }

    /// Binds the names of a pattern to values that are not known.
    fn shadow(&mut self, pat: &Pat) {
        for name in bound_names(pat) {
            let place = self.new_place();
            self.name(name, place);
        }
    }

    /// Binds the names of a pattern to the value of `init`.
    fn bind(&mut self, pat: &Pat, init: &Expr) {
        match (unwrapped(pat), peel(init)) {
            (Pat::Tuple(pats), Expr::Tuple(values)) if pats.elems.len() == values.elems.len() => {
                // Every value is made before any of the names is bound.
                let made: Vec<_> = values.elems.iter().map(|value| self.made(value)).collect();
                for (pat, made) in pats.elems.iter().zip(made) {
                    match unwrapped(pat) {
                        Pat::Ident(p) => self.give(p.ident.to_string(), made),
                        pat => self.shadow(pat),
                    }
                }
            }
            (Pat::Ident(p), value) => {
                let made = self.made(value);
                if let (Expr::Path(_), Made::Path(Some(place))) = (init, &made) {
                    // `let inner = held;` moves the holder, which now ends with the scope of `inner`.
                    let depth = self.scopes.len();
                    for held in self.held.iter_mut().filter(|held| held.by == *place && !held.borrowed) {
                        held.depth = depth;
                    }
                }
                let options = self.is_options(value);
                self.give(p.ident.to_string(), made);
                if options {
                    self.options.extend(self.scopes.last().and_then(|scope| scope.get(&p.ident.to_string())).cloned());
                }
            }
            (pat, _) => self.shadow(pat),
        }
    }

    /// Whether `e` is the options to open a file with, also from a local: `options.read(true)`.
    fn is_options(&self, e: &Expr) -> bool {
        is_open_options(e) || self.place(super::chain_root(e)).is_some_and(|place| self.options.contains(&place))
    }

    /// The path that a value is, or the paths of the folders that it can hold.
    fn made(&self, e: &Expr) -> Made {
        let folders = opened(e);
        if folders.is_empty() {
            let e = value(e);
            return if leads_out(e) { Made::Out } else { Made::Path(self.place(e)) };
        }
        Made::Holder(folders.into_iter().filter_map(|folder| self.place(folder)).collect())
    }

    fn give(&mut self, name: String, made: Made) {
        let place = match made {
            Made::Path(Some(place)) => place,
            Made::Path(None) => self.new_place(),
            Made::Out => format!("{OUT}{}", self.new_place()),
            Made::Holder(folders) => {
                let place = self.new_place();
                self.hold(format!("{place}.path()"), &place);
                for folder in folders {
                    self.hold(folder, &place);
                }
                place
            }
        };
        self.name(name, place);
    }

    /// The path that an expression gives; `None` when the scan does not follow it.
    fn place(&self, e: &Expr) -> Option<String> {
        match peel(e) {
            Expr::Path(p) => {
                let Some(name) = p.path.get_ident().map(ToString::to_string) else { return Some(p.path.to_token_stream().to_string()) };
                Some(self.scopes.iter().rev().find_map(|scope| scope.get(&name)).cloned().unwrap_or(name))
            }
            Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => literal(&text.value()).and_then(followed),
            Expr::Field(f) => match &f.member {
                Member::Named(name) => Some(format!("{}.{name}", self.place(&f.base)?)),
                Member::Unnamed(_) => None,
            },
            Expr::Call(c) => match peel(&c.func) {
                Expr::Path(p) if c.args.len() == 1 && is_path_new(&p.path) => self.place(&c.args[0]),
                _ => None,
            },
            Expr::MethodCall(m) => {
                let from = self.place(&m.receiver)?;
                let method = m.method.to_string();
                match m.args.first() {
                    Some(name) if method == "join" => self.joined(&from, name),
                    // Beside the path, so in the same folder.
                    Some(extension) if method == "with_extension" => followed(format!("{from}.with_extension({})", self.argument(extension))),
                    None if method == "path" => Some(format!("{from}.path()")),
                    None if SAME_PATH.contains(&method.as_str()) => Some(from),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The path of `name` in the folder at the path `from`; `None` for a literal that can lead out of the folder.
    fn joined(&self, from: &str, name: &Expr) -> Option<String> {
        if leads_out(name) {
            return None;
        }
        let name = self.argument(name);
        if name.is_empty() {
            // `folder.join("")` is the folder.
            return Some(from.to_owned());
        }
        if from.is_empty() {
            return Some(name);
        }
        // The path is in no folder that `from` is in, and it is the same one each time.
        let out = if name.starts_with(OUT) { OUT } else { "" };
        followed(format!("{out}{from}/{name}"))
    }

    /// What a method of a path takes, as text. A local stands for the value it has here, so that a name which was given
    /// another value is another name.
    fn argument(&self, e: &Expr) -> String {
        self.place(e).unwrap_or_else(|| peel(e).to_token_stream().to_string())
    }

    /// Whether `is` is true of the path of a folder held, by a local or by a field that `place` goes through.
    fn any_held(&self, place: &str, is: impl Fn(&str) -> bool) -> bool {
        let holds = |holder: &str| !self.by_path.iter().any(|by_path| by_path == holder);
        self.held.iter().any(|held| holds(&held.by) && is(&held.place))
            || self.file.holders.iter().any(|field| {
                let path = format!(".{field}.path()");
                // In a name joined to another path, the folder is not what the path starts from. An absolute name would
                // replace that path, but the source does not show whether it is one, so the call passes.
                let start = place.split('/').next().unwrap_or(place);
                start.find(&path).is_some_and(|at| holds(&place[..=at + field.len()]) && is(&place[..at + path.len()]))
            })
    }

    /// Reads a condition, and notes the holders that it finds to be `Folder::ByPath`, each once the part of the condition
    /// that finds it is read. The caller takes them away where the condition ends to hold.
    fn visit_condition(&mut self, cond: &Expr) {
        if let Expr::Binary(e) = peel(cond)
            && matches!(e.op, BinOp::And(_))
        {
            self.visit_condition(&e.left);
            return self.visit_condition(&e.right);
        }
        // `let Folder::ByPath(held) = held` gives the holder's name to its path.
        let by_path = found_by_path(cond).and_then(|holder| self.place(&holder));
        self.visit_expr(cond);
        self.by_path.extend(by_path);
    }

    /// Notes that `call` does `uses` with the path `path`.
    fn used(&mut self, path: &Expr, uses: Uses, call: &str, span: Span) {
        if uses == Uses::default() {
            return;
        }
        let Some(place) = self.place(path) else { return };
        for (param, known) in self.params.iter().zip(&mut self.uses) {
            if place == *param {
                known.itself |= uses.itself;
                known.within |= uses.within;
            } else if is_in(&place, param) {
                known.within = true;
            }
        }
        if self.any_held(&place, |folder| is_in(&place, folder) || (uses.within && place == folder)) {
            self.findings.push(finding(
                HELD_FOLDER,
                span,
                format!(
                    "`{call}` finds a file by path, in a folder that this code holds open; after the folder is opened, its path can lead to \
                     another one. Use the folder held, through a method of `Folder` or `Dir`"
                ),
            ));
        }
    }

    /// Notes what a function of the file does with the paths it gets.
    fn called<'e>(&mut self, in_impl: bool, name: &str, args: impl Iterator<Item = &'e Expr>, span: Span) {
        let calls = self.calls;
        let Some(Some(uses)) = calls.get(&(in_impl, name.to_owned())) else { return };
        for (arg, uses) in args.zip(uses) {
            self.used(arg, *uses, name, span);
        }
    }
}

/// What a local is bound to: a path, if it is known, or what holds the folder at one of the known paths.
enum Made {
    Path(Option<String>),
    /// A literal that leads out of a folder it is joined to.
    Out,
    Holder(Vec<String>),
}

/// Whether an expression is a literal for which [`literal`] gives no path, also as a `Path` or out of an `Option`:
/// `"/other"`, `Path::new("../other")`, `Some("/other").unwrap()`.
fn leads_out(e: &Expr) -> bool {
    match value(e) {
        Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => literal(&text.value()).is_none(),
        Expr::Call(c) if c.args.len() == 1 => matches!(peel(&c.func), Expr::Path(p) if is_path_new(&p.path)) && leads_out(&c.args[0]),
        Expr::MethodCall(m) if m.args.is_empty() => SAME_PATH.iter().any(|name| m.method == *name) && leads_out(&m.receiver),
        _ => false,
    }
}

/// Whether a path names `Path::new`, `PathBuf::from` or `String::from`, which give the path they take.
fn is_path_new(path: &syn::Path) -> bool {
    let path = segments(path);
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    matches!(path[..], [.., "Path", "new"] | [.., "PathBuf" | "String", "from"])
}

/// The path of a string literal, part by part: `"a"/"b"` for `a/b`, as [`Scan::joined`] writes the parts one by one. It
/// is empty for `""` and `"."`. `None` for one that starts at the root or at a drive, or that goes to a parent, also as
/// `a/../b`: when `a` is a link, `a/..` is the parent of the folder that it names.
fn literal(text: &str) -> Option<String> {
    let drive = text.get(1..2) == Some(":");
    if text.starts_with(['/', '\\']) || drive || text.split('/').any(|part| part == "..") {
        return None;
    }
    let parts: Vec<String> = text.split('/').filter(|part| !matches!(*part, "" | ".")).map(|part| format!("{part:?}")).collect();
    Some(parts.join("/"))
}

/// A path made from others, unless it is longer than [`MAX_PLACE`]: `path = path.join(&path)` doubles it each time.
fn followed(place: String) -> Option<String> {
    (place.len() <= MAX_PLACE).then_some(place)
}

fn is_in(place: &str, folder: &str) -> bool {
    place.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// What a function or a method of `std` does with the path it takes.
fn uses_of(name: &str) -> Uses {
    Uses { itself: true, within: LISTS.contains(&name) }
}

/// Whether a chain of method calls starts from `File::options()` or `OpenOptions::new()`.
fn is_open_options(e: &Expr) -> bool {
    let Expr::Call(c) = peel(super::chain_root(e)) else { return false };
    let Expr::Path(p) = peel(&c.func) else { return false };
    let path = segments(&p.path);
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    matches!(path[..], [.., "File", "options"] | [.., "OpenOptions", "new"])
}

impl<'ast> Visit<'ast> for Scan<'_> {
    // The functions of the file are read one by one.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.scope(|scan| visit::visit_block(scan, block));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let attrs: &[Attribute] = match stmt {
            Stmt::Local(local) => &local.attrs,
            Stmt::Macro(mac) => &mac.attrs,
            Stmt::Expr(Expr::Block(e), _) => &e.attrs,
            Stmt::Expr(Expr::Call(e), _) => &e.attrs,
            Stmt::Expr(Expr::If(e), _) => &e.attrs,
            Stmt::Expr(Expr::MethodCall(e), _) => &e.attrs,
            Stmt::Expr(..) | Stmt::Item(_) => &[],
        };
        if !is_test_code(attrs) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let Some(init) = &local.init else { return self.shadow(&local.pat) };
        self.visit_expr(&init.expr);
        if let Some((_, other)) = &init.diverge {
            // The code after the `let` does not run after this branch.
            self.branch(None, |scan| scan.visit_expr(other));
        }
        self.bind(&local.pat, &init.expr);
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.bind(&e.pat, &e.expr);
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        let Expr::Path(to) = peel(&e.left) else { return };
        let Some(name) = to.path.get_ident().map(ToString::to_string) else { return };
        let Some(old) = self.scopes.iter().rev().find_map(|scope| scope.get(&name)).cloned() else { return };
        let made = self.made(&e.right);
        if self.held.iter().any(|held| held.by == old) {
            // A holder that gets a value which is not followed, as in `held = commit.keep()`, holds the same folder.
            if matches!(made, Made::Path(None)) && !is_call(&e.right, is_by_path) {
                return;
            }
            self.held.retain(|held| held.by != old);
        }
        if let Some(depth) = self.scopes.iter().rposition(|scope| scope.contains_key(&name)) {
            // The new value stays in the scope of the local.
            let inner = self.scopes.split_off(depth + 1);
            self.give(name, made);
            self.scopes.extend(inner);
        }
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        if !matches!(e.op, BinOp::And(_)) {
            return visit::visit_expr_binary(self, e);
        }
        // The right side runs only when the left one is true.
        let known = self.by_path.len();
        self.visit_condition(&e.left);
        self.visit_expr(&e.right);
        self.by_path.truncate(known);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        let then = self.branch(None, |scan| {
            scan.visit_condition(&e.cond);
            scan.visit_block(&e.then_branch);
        });
        let mut ends = Vec::new();
        if !block_returns(&e.then_branch) {
            ends.push(then);
        }
        match &e.else_branch {
            Some((_, other)) => {
                let end = self.branch(None, |scan| scan.visit_expr(other));
                if !returns(other) {
                    ends.push(end);
                }
            }
            None => ends.push(self.end()),
        }
        self.join(ends);
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.scope(|scan| visit::visit_expr_while(scan, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.scope(|scan| {
            scan.shadow(&e.pat);
            scan.visit_block(&e.body);
        });
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        self.visit_expr(&e.expr);
        let mut ends = Vec::new();
        for arm in &e.arms {
            let by_path = if matches_by_path(&arm.pat) { self.place(&e.expr) } else { None };
            let end = self.branch(by_path, |scan| {
                scan.bind(&arm.pat, &e.expr);
                if let Some((_, guard)) = &arm.guard {
                    scan.visit_expr(guard);
                }
                scan.visit_expr(&arm.body);
            });
            if !returns(&arm.body) {
                ends.push(end);
            }
        }
        self.join(ends);
    }

    fn visit_expr_closure(&mut self, e: &'ast syn::ExprClosure) {
        // The closure runs later, or not at all, so the code after it does not start from its end.
        self.branch(None, |scan| {
            for pat in &e.inputs {
                match pat {
                    Pat::Type(p) => _ = scan.param(&p.pat, &p.ty),
                    pat => scan.shadow(pat),
                }
            }
            scan.visit_expr(&e.body);
        });
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        visit::visit_expr_call(self, e);
        let Expr::Path(p) = peel(&e.func) else { return };
        let path = segments(&p.path);
        if let Some(name) = self.file.fs_function(&path) {
            // The second argument of `write` is what the file gets.
            let paths = if name == "write" { 1 } else { 2 };
            for arg in e.args.iter().take(paths) {
                self.used(arg, uses_of(&name), &name, p.span());
            }
            return;
        }
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        match path[..] {
            ["drop"] | [.., "mem", "drop"] => {
                // The folder is no longer held.
                let holder = e.args.first().and_then(|arg| self.place(arg));
                self.held.retain(|held| Some(&held.by) != holder.as_ref());
            }
            // A local can hide the function of its name.
            [name] if !self.scopes.iter().any(|scope| scope.contains_key(name)) => self.called(false, name, e.args.iter(), p.span()),
            ["self", name] => self.called(false, name, e.args.iter(), p.span()),
            ["Self", name] => {
                // The uses leave out `self`, which this form passes as the first argument.
                let takes_self = self.file.functions.iter().any(|f| f.in_impl && f.sig.ident == name && f.sig.receiver().is_some());
                self.called(true, name, e.args.iter().skip(usize::from(takes_self)), p.span());
            }
            _ => {}
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, e);
        let method = e.method.to_string();
        if e.args.is_empty() && PATH_READS.contains(&method.as_str()) {
            self.used(&e.receiver, uses_of(&method), &method, e.method.span());
        } else if method == "open" && self.is_options(&e.receiver) {
            for arg in &e.args {
                self.used(arg, uses_of(&method), &method, e.method.span());
            }
        } else if matches!(peel(&e.receiver), Expr::Path(p) if p.path.is_ident("self")) {
            self.called(true, &method, e.args.iter(), e.method.span());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in macro_args(mac) {
            Scan::visit_expr(self, &arg);
        }
    }
}
