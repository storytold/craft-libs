//! `http/logged-credential`: credentials sent through `ureq` without asking whether the log records them.

use std::collections::HashMap;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, ExprCall, ExprMethodCall, ExprPath, ImplItem, Item, Lit, Stmt, TraitItem, UseTree, Visibility};

use super::random_source::quotes;
use super::thread_spawn::leading_exprs;
use super::{LOGGED_CREDENTIAL, finding, is_test_fn, macro_args, peel, type_name, ui_rules::bound_names};
use crate::report::Finding;
use crate::rules::is_test_support_attr;
use crate::time_bounds::{bound_name, item_attrs, stmt_attrs};

/// The functions of `craft_http_log` that tell what the log records: the bytes of requests, and whole addresses.
const CHECKS: [&str; 2] = ["records_bytes", "records_addresses"];
const BYTES: usize = 0;
const ADDRESSES: usize = 1;

/// Words of a header's name that say that its value is a credential.
const HEADER_WORDS: [&str; 11] =
    ["authorization", "auth", "cookie", "session", "token", "secret", "password", "credential", "credentials", "apikey", "passphrase"];

/// Words that make the word `key` after them a credential, as in `X-Api-Key`.
const KEY_WORDS: [&str; 4] = ["api", "access", "private", "subscription"];

/// Names of form fields and query parameters whose value is a credential.
const FIELDS: [&str; 12] = [
    "access_token",
    "api_key",
    "apikey",
    "assertion",
    "client_assertion",
    "client_secret",
    "code_verifier",
    "id_token",
    "password",
    "refresh_token",
    "secret",
    "token",
];

/// The methods of `Option` that run a closure on the value before they return. Without a value there is no credential.
const RUN_AT_ONCE: [&str; 4] = ["and_then", "is_some_and", "map_or", "map_or_else"];

/// The findings of a file that ships. `crate_root` tells whether `crate::` names the items of this file.
pub(super) fn check(tree: &syn::File, crate_root: bool) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    // An item can come after the code that names it, so the first walk only finds the constants and the imports.
    let mut first = Walk::new(crate_root, Names::default());
    first.visit_file(tree);
    if !first.client {
        return Vec::new();
    }
    let mut walk = Walk::new(crate_root, first.names);
    walk.visit_file(tree);
    Graph::of(&walk.functions).findings()
}

/// Whether the attributes make code test code or test support.
fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

fn check_module(path: &[String]) -> bool {
    matches!(path, [name] if name == "craft_http_log") || matches!(path, [root, name] if root == "craft" && name == "http_log")
}

/// Where an item is: the modules around it that the file writes out, the type or trait around it, and its name.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    modules: Vec<String>,
    owner: Option<String>,
    name: String,
}

/// A name in the code, with the place where the search for its item starts.
struct Reference {
    key: Key,
    /// Whether the item can also be in a module further out, which an import such as `use super::*` brings in.
    outward: bool,
}

impl Reference {
    fn find<'m, T>(&self, items: &'m HashMap<Key, T>) -> Option<&'m T> {
        let mut key = self.key.clone();
        loop {
            if let Some(found) = items.get(&key) {
                return Some(found);
            }
            if !self.outward || key.modules.pop().is_none() {
                return None;
            }
        }
    }
}

/// What the names of a file stand for.
#[derive(Default)]
struct Names {
    /// The string constants outside functions. A `cfg` can choose between constants of one name, so one can have several
    /// values.
    constants: HashMap<Key, Vec<String>>,
    /// The names that imports give the functions in [`CHECKS`], with their index.
    checks: HashMap<Key, usize>,
    /// The names that imports give the crate of [`CHECKS`].
    check_crates: HashMap<Key, ()>,
}

/// A function, or a part that can run separately, such as a closure, an async block, or code under a `cfg`.
struct Function {
    /// The name is empty for a part.
    key: Key,
    /// The function around a part.
    parent: Option<usize>,
    /// Whether only this file can call it.
    private: bool,
    /// Which of [`CHECKS`] it calls itself.
    asks: [bool; 2],
    /// The credentials that it adds to requests.
    sends: Vec<Send>,
    /// The functions that it calls.
    calls: Vec<Reference>,
    /// Every path in it that can name a function.
    names: Vec<Reference>,
}

struct Send {
    span: Span,
    what: String,
    /// Whether the credential is in the address.
    address: bool,
}

impl Send {
    fn finding(&self, missing_bytes: bool, missing_addresses: bool) -> Option<Finding> {
        let ask = match (missing_bytes, self.address && missing_addresses) {
            (true, true) => "`craft_http_log::records_bytes()` and `records_addresses()`",
            (true, false) => "`craft_http_log::records_bytes()`",
            (false, true) => "`craft_http_log::records_addresses()`",
            (false, false) => return None,
        };
        let message =
            format!("{} is sent without asking {ask} first; at trace level the HTTP client writes the bytes of requests to the log", self.what);
        Some(finding(LOGGED_CREDENTIAL, self.span, message))
    }
}

/// What a local holds, as far as the rule follows it.
#[derive(Clone)]
enum Local {
    /// Pairs of a name and a value, with the credential among them.
    Fields(String),
    /// Possible header or field names. A branch can leave a name unknown.
    Text(Vec<Option<String>>),
    /// An answer that a server builds.
    Response,
    /// A value of the named type, whose methods this file can have.
    Of(String),
}

/// Collects the functions of a file outside test code.
struct Walk {
    names: Names,
    crate_root: bool,
    /// The modules around the walk.
    modules: Vec<String>,
    /// The type or trait around the walk.
    owner: Option<String>,
    /// Whether the walk is in an `impl` of a trait, whose methods other files can call.
    of_trait: bool,
    /// The index of the function around the walk. The first one stands for the code outside every function.
    current: usize,
    /// Local bindings by block. An unknown value can still shadow a binding.
    locals: Vec<HashMap<String, Option<Local>>>,
    branching: bool,
    /// Whether the file names `ureq`.
    client: bool,
    functions: Vec<Function>,
}

impl Walk {
    fn new(crate_root: bool, names: Names) -> Self {
        let mut walk = Self {
            names,
            crate_root,
            modules: Vec::new(),
            owner: None,
            of_trait: false,
            current: 0,
            locals: vec![HashMap::new()],
            branching: false,
            client: false,
            functions: Vec::new(),
        };
        walk.add_function(String::new(), None, false);
        walk
    }

    fn key(&self, name: String) -> Key {
        Key { modules: self.modules.clone(), owner: self.owner.clone(), name }
    }

    /// A name of the module around the walk, outside a type or trait.
    fn module_key(&self, name: String) -> Key {
        Key { owner: None, ..self.key(name) }
    }

    fn add_function(&mut self, name: String, parent: Option<usize>, private: bool) {
        let key = self.key(name);
        self.functions.push(Function { key, parent, private, asks: [false; 2], sends: Vec::new(), calls: Vec::new(), names: Vec::new() });
    }

    /// Runs a walk inside a function.
    fn within(&mut self, sig: &syn::Signature, private: bool, walk: impl FnOnce(&mut Self)) {
        let locals = std::mem::replace(&mut self.locals, vec![HashMap::new()]);
        let branching = std::mem::replace(&mut self.branching, false);
        let around = std::mem::replace(&mut self.current, self.functions.len());
        self.add_function(sig.ident.to_string(), None, private);
        for input in &sig.inputs {
            if let syn::FnArg::Typed(input) = input {
                let owner = type_name(&input.ty).and_then(|name| if name == "Self" { self.owner.clone() } else { Some(name) });
                self.bind(&input.pat, owner.map(Local::Of), false);
            }
        }
        walk(self);
        self.current = around;
        self.locals = locals;
        self.branching = branching;
    }

    /// Runs a walk inside a part of the function around it.
    fn part(&mut self, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.current, self.functions.len());
        self.add_function(String::new(), Some(around), true);
        self.branch(walk);
        self.current = around;
    }

    fn branch(&mut self, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.branching, true);
        walk(self);
        self.branching = around;
    }

    fn conditional(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        if for_tests(attrs) {
            return;
        }
        // A question under a `cfg` covers only what that part sends.
        if attrs.iter().any(|attr| attr.path().is_ident("cfg")) {
            self.part(walk);
        } else {
            walk(self);
        }
    }

    fn closure(&mut self, closure: &syn::ExprClosure) {
        self.scope(|walk| {
            for pat in &closure.inputs {
                walk.shadow(pat);
            }
            walk.branch(|walk| visit::visit_expr_closure(walk, closure));
        });
    }

    fn scope(&mut self, walk: impl FnOnce(&mut Self)) {
        self.locals.push(HashMap::new());
        walk(self);
        self.locals.pop();
    }

    fn shadow(&mut self, pat: &syn::Pat) {
        if let Some(scope) = self.locals.last_mut() {
            scope.extend(bound_names(pat).into_iter().map(|name| (name, None)));
        }
    }

    /// Binds the names of a pattern, a single one to `value`. With a `cfg`, another build keeps the earlier bindings.
    fn bind(&mut self, pat: &syn::Pat, value: Option<Local>, cfg: bool) {
        let single = bound_name(pat);
        for name in bound_names(pat) {
            let value = if single.is_some() { value.clone() } else { None };
            let earlier = if cfg { self.local(&name).cloned() } else { None };
            let Some(scope) = self.locals.last_mut() else { return };
            if let Some(earlier) = earlier {
                scope.insert(name.clone(), earlier);
                self.branch(|walk| walk.update_local(name, value));
            } else {
                scope.insert(name, value);
            }
        }
    }

    /// Binds the constants of a block, which no other function sees. A `cfg` can choose between constants of one name.
    fn block_constants(&mut self, block: &syn::Block) {
        let mut constants: HashMap<String, Vec<Option<String>>> = HashMap::new();
        for stmt in &block.stmts {
            if let Stmt::Item(Item::Const(item)) = stmt
                && !for_tests(&item.attrs)
            {
                let name = item.ident.to_string();
                let text = literal(&item.expr).unwrap_or_else(|| name.clone());
                constants.entry(name).or_default().push(Some(text));
            }
        }
        if let Some(scope) = self.locals.last_mut() {
            scope.extend(constants.into_iter().map(|(name, texts)| (name, Some(Local::Text(texts)))));
        }
    }

    fn condition(&mut self, expr: &Expr) {
        match peel(expr) {
            Expr::Binary(binary) if matches!(binary.op, syn::BinOp::And(_)) => {
                self.condition(&binary.left);
                self.condition(&binary.right);
            }
            Expr::Let(binding) => {
                self.visit_expr(expr);
                self.shadow(&binding.pat);
            }
            _ => self.visit_expr(expr),
        }
    }

    fn local(&self, name: &impl ToString) -> Option<&Option<Local>> {
        let name = name.to_string();
        self.locals.iter().rev().find_map(|scope| scope.get(&name))
    }

    fn update_local(&mut self, name: String, value: Option<Local>) {
        let scope = self.locals.iter().rposition(|scope| scope.contains_key(&name)).unwrap_or(self.locals.len() - 1);
        let slot = self.locals[scope].entry(name).or_default();
        if self.branching {
            match (&mut *slot, value) {
                (Some(Local::Text(before)), Some(Local::Text(after))) => {
                    for text in after {
                        if !before.contains(&text) {
                            before.push(text);
                        }
                    }
                }
                (Some(Local::Text(before)), None) if !before.contains(&None) => before.push(None),
                (Some(Local::Fields(_)), _) | (Some(Local::Text(_)), None) => {}
                (None, Some(Local::Text(mut after))) => {
                    after.push(None);
                    *slot = Some(Local::Text(after));
                }
                (_, value) => *slot = value,
            }
        } else {
            *slot = value;
        }
    }

    /// Runs a walk inside an `impl` or a trait, or inside a function outside both.
    fn owned(&mut self, owner: Option<String>, walk: impl FnOnce(&mut Self)) {
        let around = std::mem::replace(&mut self.owner, owner);
        walk(self);
        self.owner = around;
    }

    /// Where the item of a path can be; `None` when it is outside this file.
    fn reference(&self, path: &syn::Path) -> Option<Reference> {
        if path.leading_colon.is_some() {
            return None;
        }
        let mut names: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let mut key = Key { modules: self.modules.clone(), owner: None, name: names.pop()? };
        let mut outward = true;
        for name in names {
            match name.as_str() {
                "Self" => key.owner = self.owner.clone(),
                "self" => outward = false,
                "super" => {
                    key.modules.pop()?;
                    outward = false;
                }
                "crate" if self.crate_root => {
                    key.modules.clear();
                    outward = false;
                }
                "crate" => return None,
                _ if name.starts_with(char::is_uppercase) => key.owner = Some(name),
                _ => {
                    key.modules.push(name);
                    outward = false;
                }
            }
        }
        Some(Reference { key, outward })
    }

    /// Which of [`CHECKS`] a path names.
    fn asked(&self, path: &syn::Path) -> Option<usize> {
        let mut names: Vec<_> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let name = names.pop()?;
        if check_module(&names) {
            return CHECKS.iter().position(|check| *check == name);
        }
        if let Some(check) = self.reference(path).and_then(|reference| reference.find(&self.names.checks)) {
            return Some(*check);
        }
        let check = CHECKS.iter().position(|check| *check == name)?;
        let mut module = path.clone();
        module.segments.pop();
        self.reference(&module)?.find(&self.names.check_crates).map(|()| check)
    }

    fn check_imports(&mut self, tree: &UseTree, path: &mut Vec<String>) {
        match tree {
            UseTree::Path(next) => {
                path.push(next.ident.to_string());
                self.check_imports(&next.tree, path);
                path.pop();
            }
            UseTree::Group(group) => group.items.iter().for_each(|tree| self.check_imports(tree, path)),
            UseTree::Glob(_) if check_module(path) => {
                for (check, name) in CHECKS.iter().enumerate() {
                    self.names.checks.insert(self.module_key((*name).to_owned()), check);
                }
            }
            UseTree::Name(name) => self.check_import(path, &name.ident, &name.ident),
            UseTree::Rename(rename) => self.check_import(path, &rename.ident, &rename.rename),
            UseTree::Glob(_) => {}
        }
    }

    fn check_import(&mut self, path: &mut Vec<String>, name: &syn::Ident, local: &syn::Ident) {
        let local = if local == "self" { path.last().cloned().unwrap_or_default() } else { local.to_string() };
        let key = self.module_key(local);
        if name != "self" {
            if check_module(path)
                && let Some(check) = CHECKS.iter().position(|check| name == *check)
            {
                self.names.checks.insert(key, check);
                return;
            }
            path.push(name.to_string());
        }
        if check_module(path) {
            self.names.check_crates.insert(key, ());
        }
        if name != "self" {
            path.pop();
        }
    }

    /// Notes that the function around the walk calls what `expr` names.
    fn call(&mut self, expr: &Expr) {
        // A local such as a closure hides a function and an import of the same name.
        if let Expr::Path(path) = peel(expr)
            && path.path.get_ident().is_none_or(|name| self.local(name).is_none())
        {
            let (asked, reference) = (self.asked(&path.path), self.reference(&path.path));
            let function = &mut self.functions[self.current];
            asked.into_iter().for_each(|check| function.asks[check] = true);
            function.calls.extend(reference);
        }
    }

    /// The texts that a name in the code can stand for, including unknown names.
    fn texts(&self, name: &Expr) -> Vec<Option<String>> {
        if let Some(text) = literal(name) {
            return vec![Some(text)];
        }
        match peel(name) {
            Expr::Path(path) => {
                if let Some(local) = path.path.get_ident().and_then(|name| self.local(name)) {
                    return match local {
                        Some(Local::Text(texts)) => texts.clone(),
                        _ => vec![None],
                    };
                }
                if let Some(texts) = self.reference(&path.path).and_then(|reference| reference.find(&self.names.constants)) {
                    return texts.iter().cloned().map(Some).collect();
                }
                // A constant of another file or crate, such as `header::AUTHORIZATION`, is named for its text.
                vec![path.path.segments.last().map(|last| last.ident.to_string()).filter(|last| !last.contains(char::is_lowercase))]
            }
            other => wrapped(other).map_or_else(|| vec![None], |expr| self.texts(expr)),
        }
    }

    /// The credential in the header that `name` names.
    fn header(&self, name: &Expr) -> Option<String> {
        let texts = self.texts(name);
        let unknown = texts.contains(&None);
        texts
            .into_iter()
            .flatten()
            .find(|text| names_credential(text))
            .map(|text| format!("the credential in the header `{}`", text.replace('_', "-")))
            .or_else(|| unknown.then(|| "a header that the caller names".to_owned()))
    }

    /// The credential in the field or parameter that `name` names.
    fn field(&self, name: &Expr) -> Option<String> {
        let field = self.texts(name).into_iter().flatten().map(|text| text.to_ascii_lowercase()).find(|text| FIELDS.contains(&text.as_str()))?;
        Some(format!("the credential in the field `{field}`"))
    }

    /// The first credential in a list of pairs of a name and a value.
    fn fields(&self, pairs: &Expr) -> Option<String> {
        let of_all = |pairs: &Punctuated<Expr, syn::Token![,]>| pairs.iter().find_map(|pair| self.pair(pair));
        match peel(pairs) {
            Expr::Array(array) => of_all(&array.elems),
            Expr::Macro(mac) if mac.mac.path.segments.last().is_some_and(|last| last.ident == "vec") => {
                macro_args(&mac.mac).iter().find_map(|pair| self.pair(pair))
            }
            Expr::MethodCall(call) if call.args.is_empty() => self.fields(&call.receiver),
            Expr::Path(path) => match self.local(path.path.get_ident()?)? {
                Some(Local::Fields(what)) => Some(what.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether a chain builds or receives an answer.
    fn response(&self, expr: &Expr) -> bool {
        let from_response = |path: &syn::Path| {
            path.segments.iter().any(|segment| segment.ident == "Response")
                || path.get_ident().is_some_and(|name| matches!(self.local(name), Some(Some(Local::Response))))
        };
        receiver_chain(expr).any(|expr| match expr {
            Expr::Path(path) => from_response(&path.path),
            Expr::Call(call) => matches!(peel(&call.func), Expr::Path(path) if from_response(&path.path)
                || call.args.len() == 1 && path.path.segments.len() == 2
                    && path.path.segments[0].ident == "ureq" && path.path.segments[1].ident == "run"),
            Expr::MethodCall(call) => matches!(
                (call.method.to_string().as_str(), call.args.len()),
                ("call" | "send_empty", 0) | ("send" | "send_json" | "send_form" | "run", 1)
            ),
            _ => false,
        })
    }

    fn local_value(&self, expr: &Expr) -> Option<Local> {
        if let Expr::Path(path) = peel(expr) {
            if is_self(expr) {
                return self.owner.clone().map(Local::Of);
            }
            if let Some(local) = path.path.get_ident().and_then(|name| self.local(name)) {
                return local.clone();
            }
            let texts = self.texts(expr);
            return texts.iter().any(Option::is_some).then_some(Local::Text(texts));
        }
        if self.response(expr) {
            Some(Local::Response)
        } else if let Some(text) = literal(expr) {
            Some(Local::Text(vec![Some(text)]))
        } else {
            self.fields(expr).map(Local::Fields)
        }
    }

    /// The type of a method's receiver, when it is `self`, a local for it or a parameter.
    fn receiver_type(&self, receiver: &Expr) -> Option<String> {
        if is_self(receiver) {
            return self.owner.clone();
        }
        let Expr::Path(path) = peel(receiver) else { return None };
        match self.local(path.path.get_ident()?)? {
            Some(Local::Of(owner)) => Some(owner.clone()),
            _ => None,
        }
    }

    fn pair(&self, pair: &Expr) -> Option<String> {
        match peel(pair) {
            Expr::Tuple(pair) => self.field(pair.elems.first()?),
            _ => None,
        }
    }

    /// What a method call adds to a request, and whether it is in the address.
    fn sent(&self, call: &ExprMethodCall) -> Option<(String, bool)> {
        // `self.header(..)` is a method of a type of this file, and an answer that a server builds is no request.
        if is_self(&call.receiver) || self.response(&call.receiver) {
            return None;
        }
        let in_map = || receiver_chain(&call.receiver).any(|expr| matches!(expr, Expr::MethodCall(call) if call.method == "headers_mut"));
        match (call.method.to_string().as_str(), call.args.len()) {
            ("header" | "header_raw", 2) => Some((self.header(&call.args[0])?, false)),
            ("insert" | "append", 2) if in_map() => Some((self.header(&call.args[0])?, false)),
            ("query" | "query_raw", 2) => Some((self.field(&call.args[0])?, true)),
            ("query_pairs" | "query_pairs_raw", 1) => Some((self.fields(&call.args[0])?, true)),
            ("send_form", 1) => Some((self.fields(&call.args[0])?, false)),
            _ => None,
        }
    }

    fn add_constant(&mut self, name: &syn::Ident, value: &Expr) {
        if let Some(text) = literal(value) {
            let key = self.key(name.to_string());
            self.names.constants.entry(key).or_default().push(text);
        }
    }
}

/// The receiver chain, including calls wrapped in `?` or parentheses.
fn receiver_chain(expr: &Expr) -> impl Iterator<Item = &Expr> {
    std::iter::successors(Some(peel(expr)), |expr| match expr {
        Expr::MethodCall(call) => Some(peel(&call.receiver)),
        Expr::Try(attempt) => Some(peel(&attempt.expr)),
        _ => None,
    })
}

/// The expression inside `name.as_str()` or `HeaderName::from_static(name)`.
fn wrapped(expr: &Expr) -> Option<&Expr> {
    match peel(expr) {
        Expr::MethodCall(call) if call.args.is_empty() => Some(&call.receiver),
        Expr::Call(call) if call.args.len() == 1 => call.args.first(),
        _ => None,
    }
}

/// The value of a string literal, also inside what [`wrapped`] looks into.
fn literal(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Lit(lit) => match &lit.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        other => literal(wrapped(other)?),
    }
}

/// Whether the name of a header says that its value is a credential.
fn names_credential(header: &str) -> bool {
    let header = header.to_ascii_lowercase();
    let words: Vec<&str> = header.split(['-', '_']).collect();
    words.iter().any(|word| HEADER_WORDS.contains(word)) || words.windows(2).any(|pair| KEY_WORDS.contains(&pair[0]) && pair[1] == "key")
}

fn is_self(expr: &Expr) -> bool {
    matches!(peel(expr), Expr::Path(path) if path.path.is_ident("self"))
}

impl<'ast> Visit<'ast> for Walk {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if !matches!(item, ImplItem::Fn(f) if for_tests(&f.attrs)) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if !matches!(item, TraitItem::Fn(f) if for_tests(&f.attrs)) {
            visit::visit_trait_item(self, item);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.conditional(stmt_attrs(stmt), |walk| visit::visit_stmt(walk, stmt));
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.conditional(&arm.attrs, |walk| {
            walk.scope(|walk| {
                walk.shadow(&arm.pat);
                visit::visit_arm(walk, arm);
            });
        });
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.conditional(&field.attrs, |walk| visit::visit_field_value(walk, field));
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scope(|walk| {
            walk.block_constants(block);
            visit::visit_block(walk, block);
        });
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if matches!(expr, Expr::If(_) | Expr::Match(_) | Expr::ForLoop(_) | Expr::While(_) | Expr::Loop(_)) {
            self.branch(|walk| visit::visit_expr(walk, expr));
        } else {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        self.scope(|walk| {
            walk.condition(&expr.cond);
            walk.visit_block(&expr.then_branch);
        });
        if let Some((_, other)) = &expr.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, expr: &'ast syn::ExprWhile) {
        self.scope(|walk| {
            walk.condition(&expr.cond);
            walk.visit_block(&expr.body);
        });
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        self.visit_pat(&expr.pat);
        self.visit_expr(&expr.expr);
        self.scope(|walk| {
            walk.shadow(&expr.pat);
            walk.visit_block(&expr.body);
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let value = local.init.as_ref().and_then(|init| self.local_value(&init.expr));
        self.bind(&local.pat, value, local.attrs.iter().any(|attr| attr.path().is_ident("cfg")));
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        visit::visit_macro(self, mac);
        if quotes(mac) {
            return;
        }
        let args = mac.parse_body_with(leading_exprs).unwrap_or_default();
        let walk = |walk: &mut Self| {
            for arg in &args {
                match arg {
                    // In `format!("{now}", now = 5)` the name stands for the argument.
                    Expr::Assign(named) => Walk::visit_expr(walk, &named.right),
                    arg => Walk::visit_expr(walk, arg),
                }
            }
        };
        // A release build does not run the arguments of `debug_assert!` and the like.
        if mac.path.segments.last().is_some_and(|name| name.ident.to_string().starts_with("debug_assert")) {
            self.part(walk);
        } else {
            walk(self);
        }
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, assign);
        if let Expr::Path(path) = peel(&assign.left)
            && let Some(name) = path.path.get_ident()
        {
            let value = self.local_value(&assign.right);
            self.update_local(name.to_string(), value);
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.part(|walk| walk.closure(closure));
    }

    fn visit_expr_async(&mut self, block: &'ast syn::ExprAsync) {
        self.part(|walk| visit::visit_expr_async(walk, block));
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.modules.push(item.ident.to_string());
        visit::visit_item_mod(self, item);
        self.modules.pop();
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.check_imports(&item.tree, &mut Vec::new());
        visit::visit_item_use(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        // A constant inside a function is one of its locals.
        if self.current == 0 {
            self.add_constant(&item.ident, &item.expr);
        }
        visit::visit_item_const(self, item);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if !for_tests(&item.attrs) {
            self.add_constant(&item.ident, &item.expr);
            visit::visit_impl_item_const(self, item);
        }
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        if !for_tests(&item.attrs) {
            visit::visit_trait_item_const(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let around = std::mem::replace(&mut self.of_trait, item.trait_.is_some());
        self.owned(type_name(&item.self_ty), |walk| visit::visit_item_impl(walk, item));
        self.of_trait = around;
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.owned(Some(item.ident.to_string()), |walk| visit::visit_item_trait(walk, item));
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let private = matches!(f.vis, Visibility::Inherited);
        self.owned(None, |walk| walk.within(&f.sig, private, |walk| visit::visit_item_fn(walk, f)));
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        let private = !self.of_trait && matches!(f.vis, Visibility::Inherited);
        self.within(&f.sig, private, |walk| visit::visit_impl_item_fn(walk, f));
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        self.within(&f.sig, false, |walk| visit::visit_trait_item_fn(walk, f));
    }

    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        self.client |= ident == "ureq";
    }

    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        // A local such as a closure hides a function of the same name.
        if path.path.get_ident().is_none_or(|name| self.local(name).is_none()) {
            let reference = self.reference(&path.path);
            self.functions[self.current].names.extend(reference);
        }
        visit::visit_expr_path(self, path);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.call(&call.func);
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if let Some(owner) = self.receiver_type(&call.receiver) {
            let key = Key { owner: Some(owner), ..self.key(call.method.to_string()) };
            let reference = || Reference { key: key.clone(), outward: true };
            let (called, named) = (reference(), reference());
            let function = &mut self.functions[self.current];
            function.calls.push(called);
            function.names.push(named);
        }
        if let Some((what, address)) = self.sent(call) {
            self.functions[self.current].sends.push(Send { span: call.method.span(), what, address });
        }
        // `form.push(("client_secret", secret))`
        if let (Expr::Path(list), Some(pair), 1) = (peel(&call.receiver), call.args.first(), call.args.len())
            && call.method == "push"
            && let (Some(list), Some(what)) = (list.path.get_ident(), self.pair(pair))
        {
            self.update_local(list.to_string(), Some(Local::Fields(what)));
        }
        if !RUN_AT_ONCE.contains(&call.method.to_string().as_str()) {
            visit::visit_expr_method_call(self, call);
            return;
        }
        self.visit_expr(&call.receiver);
        for arg in &call.args {
            self.call(arg);
            match arg {
                Expr::Closure(closure) => self.closure(closure),
                arg => self.visit_expr(arg),
            }
        }
    }
}

/// The functions of a file and which of them ask first.
struct Graph<'a> {
    functions: &'a [Function],
    /// The functions that each function calls, by index. A name can stand for several, each under a `cfg` of its own.
    calls: Vec<Vec<Vec<usize>>>,
    /// The functions that name each function, without itself, and the function around a part.
    callers: Vec<Vec<usize>>,
    /// Whether each function adds a credential, itself or through a part or a function that it calls.
    adds: Vec<bool>,
}

impl<'a> Graph<'a> {
    fn of(functions: &'a [Function]) -> Self {
        let mut by_key: HashMap<Key, Vec<usize>> = HashMap::new();
        for (i, function) in functions.iter().enumerate() {
            by_key.entry(function.key.clone()).or_default().push(i);
        }
        let mut callers = vec![Vec::new(); functions.len()];
        for (i, function) in functions.iter().enumerate() {
            let enclosing = std::iter::successors(Some(i), |index| functions[*index].parent).last();
            for &named in function.names.iter().filter_map(|name| name.find(&by_key)).flatten() {
                if Some(named) != enclosing {
                    callers[named].push(i);
                }
            }
            callers[i].extend(function.parent);
        }
        let calls: Vec<Vec<Vec<usize>>> =
            functions.iter().map(|function| function.calls.iter().filter_map(|call| call.find(&by_key).cloned()).collect()).collect();
        let mut adds: Vec<bool> = functions.iter().map(|function| !function.sends.is_empty()).collect();
        loop {
            let before = adds.clone();
            for (i, function) in functions.iter().enumerate() {
                adds[i] |= calls[i].iter().flatten().any(|called| adds[*called]);
                if let Some(parent) = function.parent {
                    adds[parent] |= adds[i];
                }
            }
            if adds == before {
                return Self { functions, calls, callers, adds };
            }
        }
    }

    fn findings(&self) -> Vec<Finding> {
        let open = [BYTES, ADDRESSES].map(|check| self.open(check));
        self.functions
            .iter()
            .enumerate()
            .flat_map(|(i, function)| {
                let (bytes, addresses) = (open[BYTES][i], open[ADDRESSES][i]);
                function.sends.iter().filter_map(move |send| send.finding(bytes, addresses))
            })
            .collect()
    }

    /// Which functions can run without the check. A function that calls it cannot, itself or through a function that adds
    /// no credential of its own. Neither can a private one that only such functions reach, also when functions call each
    /// other in a circle.
    fn open(&self, check: usize) -> Vec<bool> {
        let mut asks: Vec<bool> = self.functions.iter().map(|function| function.asks[check]).collect();
        spread(&mut asks, |i, asks| self.calls[i].iter().any(|called| called.iter().all(|called| !self.adds[*called] && asks[*called])));
        let mut reached = asks.clone();
        spread(&mut reached, |i, reached| self.functions[i].private && self.callers[i].iter().any(|caller| reached[*caller]));
        let mut open: Vec<bool> = reached.into_iter().map(|reached| !reached).collect();
        spread(&mut open, |i, open| !asks[i] && self.callers[i].iter().any(|caller| open[*caller]));
        open
    }
}

/// Marks each function for which `holds`, until the marks no longer change.
fn spread(marks: &mut Vec<bool>, holds: impl Fn(usize, &[bool]) -> bool) {
    loop {
        let next: Vec<bool> = marks.iter().enumerate().map(|(i, mark)| *mark || holds(i, marks)).collect();
        if next == *marks {
            return;
        }
        *marks = next;
    }
}
