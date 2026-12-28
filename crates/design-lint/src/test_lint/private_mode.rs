//! `file/private-mode`: files and folders that are made for the user alone by their mode, and with their folder's access
//! list on Windows or macOS.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use proc_macro2::Span;
use quote::ToTokens;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::visit_mut::VisitMut;
use syn::{Attribute, BinOp, Expr, ExprCall, ExprMethodCall, Item, Lit, Macro, Meta, MetaList, Signature, Stmt, Token, UnOp};

use super::{PRIVATE_MODE, finding, imports, is_test_fn, macro_args, peel};
use crate::report::Finding;
use crate::rules::is_test_support_attr;
use crate::time_bounds::{bound_name, expr_attrs, item_attrs, stmt_attrs};

/// The module of `craft_platform` that gives a file or a folder an access list of its user, and the crate that it is.
const MODULES: [&str; 2] = ["owner_only", "craft_owner_only"];

/// The functions of [`MODULES`] that give one on Windows, with what they give it to.
const WINDOWS_GUARDS: [(&str, Guards); 10] = [
    ("create_private_dir", Guards::FOLDER),
    ("create_private_dir_where_kept", Guards::FOLDER),
    ("create_private_dir_all_where_kept", Guards::FOLDER),
    ("open_new_private_file_where_kept", Guards::FILE),
    ("create_private_file", Guards::FILE),
    ("create_private_file_unsynced", Guards::FILE),
    ("create_private_file_for_current_user", Guards::FILE),
    ("open_new_private_file", Guards::FILE),
    ("restrict_to_owner", Guards::MADE),
    ("restrict_to_owner_where_kept", Guards::MADE),
];

/// The functions of [`MODULES`] that avoid, remove or read a macOS access control list.
/// Handles that other users opened before removal stay open.
const MACOS_GUARDS: [(&str, Guards); 11] = [
    ("create_private_dir_where_kept", Guards::FOLDER),
    ("create_private_dir_all_where_kept", Guards::FOLDER),
    ("open_new_file_without_list", Guards::FILE),
    ("replace_if_listed", Guards::FILE),
    ("restrict_to_owner_where_kept", Guards::FOLDER_OR_EXISTING),
    ("remove_access_list", Guards::FOLDER_OR_EXISTING),
    ("remove_access_list_that_allows", Guards::FOLDER_OR_EXISTING),
    ("remove_access_list_of", Guards::FOLDER_OR_EXISTING),
    ("remove_access_list_opened_at", Guards::FOLDER_OR_EXISTING),
    ("remove_access_list_if_private", Guards::FOLDER_OR_EXISTING),
    ("has_access_list", Guards::EXISTING),
];

/// The bits of a mode for the group and others.
const OTHERS: u32 = 0o077;

/// The bits of a mode for the owner, the group and others.
const PERMISSIONS: u32 = 0o777;

/// Whether the attributes make code test code or test support.
fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

/// Whether a file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    src.contains("mode") && src.contains("cfg")
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let names = Names::of(tree);
    // One place can be open to others on both systems, and it gets one finding.
    let mut open: BTreeMap<(usize, usize), (&Place, Vec<System>)> = BTreeMap::new();
    let walked = [System::Windows, System::MacOs].map(|system| (system, functions(tree, &names, system)));
    for (system, functions) in &walked {
        let checked = checked_with_callers(functions);
        for (function, checked) in functions.iter().zip(checked) {
            let places = function.places.iter().filter(|place| match place.what {
                What::Existing => !checked,
                What::Folder | What::File => !function.is_private(functions, place.what),
            });
            for place in places {
                let start = place.span.start();
                open.entry((start.line, start.column)).or_insert_with(|| (place, Vec::new())).1.push(*system);
            }
        }
    }
    open.into_values().map(|(place, systems)| place.finding(&systems)).collect()
}

/// The functions of a file with what they do on `system`.
fn functions(tree: &syn::File, names: &Names, system: System) -> Vec<Function> {
    let mut walk = Walk { names, system, on_system: true, on_windows: true, scope: Vec::new(), modules: 0, functions: Vec::new(), current: None };
    walk.under(&tree.attrs, |walk| visit::visit_file(walk, tree));
    let mut functions = walk.functions;
    follow_calls(&mut functions);
    functions
}

/// A system where a file can be open to others whatever its mode is.
#[derive(Clone, Copy, PartialEq)]
enum System {
    Windows,
    MacOs,
}

impl System {
    /// The functions of [`MODULES`] that count there.
    fn guards(self) -> &'static [(&'static str, Guards)] {
        match self {
            Self::Windows => &WINDOWS_GUARDS,
            Self::MacOs => &MACOS_GUARDS,
        }
    }

    /// Whether an attribute is a `cfg` that does not hold there outside tests.
    fn is_left_out_by(self, attr: &Attribute) -> bool {
        attr.path().is_ident("cfg") && attr.parse_args::<Meta>().is_ok_and(|condition| self.holds(&condition) == Some(false))
    }

    /// The value of a condition there outside tests; `None` when it depends on something else.
    fn holds(self, condition: &Meta) -> Option<bool> {
        match condition {
            Meta::Path(path) if path.is_ident("windows") => Some(self == Self::Windows),
            Meta::Path(path) if path.is_ident("unix") => Some(self == Self::MacOs),
            Meta::Path(path) if path.is_ident("test") => Some(false),
            Meta::NameValue(pair) => {
                let Expr::Lit(syn::ExprLit { lit: Lit::Str(value), .. }) = &pair.value else { return None };
                let (os, family) = match self {
                    Self::Windows => ("windows", "windows"),
                    Self::MacOs => ("macos", "unix"),
                };
                let value = value.value();
                if pair.path.is_ident("target_os") {
                    Some(value == os)
                } else if pair.path.is_ident("target_family") {
                    Some(value == family)
                } else if pair.path.is_ident("target_vendor") {
                    match self {
                        Self::MacOs => Some(value == "apple"),
                        Self::Windows if value == "apple" => Some(false),
                        Self::Windows => None,
                    }
                } else {
                    None
                }
            }
            Meta::List(list) if list.path.is_ident("not") => self.holds(&list.parse_args().ok()?).map(|holds| !holds),
            Meta::List(list) if list.path.is_ident("all") => self.all_or_any(list, false),
            Meta::List(list) if list.path.is_ident("any") => self.all_or_any(list, true),
            _ => None,
        }
    }

    /// The value of an `all(..)` or an `any(..)`, where one condition with the value `decides` settles it.
    fn all_or_any(self, list: &MetaList, decides: bool) -> Option<bool> {
        let conditions = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
        let values: Vec<Option<bool>> = conditions.iter().map(|condition| self.holds(condition)).collect();
        if values.contains(&Some(decides)) {
            Some(decides)
        } else if values.contains(&None) {
            None
        } else {
            Some(!decides)
        }
    }
}

/// What code keeps from other users: the folders and files it makes, and the access list of one that exists.
#[derive(Clone, Copy, Default, PartialEq)]
struct Guards {
    folder: bool,
    file: bool,
    existing: bool,
}

impl Guards {
    const FOLDER: Self = Self { folder: true, file: false, existing: false };
    const FILE: Self = Self { folder: false, file: true, existing: false };
    const MADE: Self = Self { folder: true, file: true, existing: false };
    const EXISTING: Self = Self { folder: false, file: false, existing: true };
    const FOLDER_OR_EXISTING: Self = Self { folder: true, file: false, existing: true };

    fn or(self, other: Self) -> Self {
        Self { folder: self.folder || other.folder, file: self.file || other.file, existing: self.existing || other.existing }
    }

    fn and(self, other: Self) -> Self {
        Self { folder: self.folder && other.folder, file: self.file && other.file, existing: self.existing && other.existing }
    }

    fn cover(self, what: What) -> bool {
        match what {
            What::Folder => self.folder,
            What::File => self.file,
            What::Existing => self.existing,
        }
    }
}

/// What a mode is set for or read from.
#[derive(Clone, Copy)]
enum What {
    /// A new folder.
    Folder,
    /// A new file.
    File,
    /// A file or folder that exists.
    Existing,
}

/// A call that gives a new file or folder a mode for its owner alone, or a comparison that takes the mode of an existing
/// one as the whole answer, in code that Windows does not compile.
struct Place {
    what: What,
    span: Span,
}

impl Place {
    fn finding(&self, systems: &[System]) -> Finding {
        let message = match self.what {
            What::Existing => "this takes a file or folder as private by its mode, and on macOS its access control list can still let others in; \
                               remove the list there with `remove_access_list_opened_at` of `craft_owner_only`"
                .to_owned(),
            What::Folder | What::File => {
                let folder = matches!(self.what, What::Folder);
                let on: Vec<&str> = systems
                    .iter()
                    .map(|system| match (system, folder) {
                        (System::Windows, true) => {
                            "on Windows it gets the access list of its folder, so make it there with `owner_only::create_private_dir` of \
                             `craft_platform`"
                        }
                        (System::Windows, false) => {
                            "on Windows it gets the access list of its folder, so make it there with \
                             `owner_only::create_private_file_for_current_user` or `owner_only::open_new_private_file` of `craft_platform`"
                        }
                        (System::MacOs, true) => {
                            "on macOS it also gets the access control list of its folder, so make it there with \
                             `create_private_dir_where_kept` of `craft_owner_only`"
                        }
                        (System::MacOs, false) => {
                            "on macOS it also gets the access control list of its folder, so make it there with \
                             `open_new_file_without_list` of `craft_owner_only`"
                        }
                    })
                    .collect();
                format!("this {} is made for its user alone by its mode; {}", if folder { "folder" } else { "file" }, on.join("; "))
            }
        };
        finding(PRIVATE_MODE, self.span, message)
    }
}

/// A name in the path of a function or of a call.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Part {
    name: String,
    /// The arguments of a type or a trait. A parameter of its `impl` is `_`, which stands for every argument.
    args: Vec<String>,
    /// The trait of an `impl Trait for Type`.
    of_trait: Option<String>,
}

impl Part {
    fn named(name: String) -> Self {
        Self { name, args: Vec::new(), of_trait: None }
    }

    /// The name of an `impl`: that of its type.
    fn of_impl(i: &syn::ItemImpl) -> Self {
        let mut ty = (*i.self_ty).clone();
        Parameters(i.generics.params.iter().filter_map(parameter).collect()).visit_type_mut(&mut ty);
        let args = if let syn::Type::Path(path) = &mut ty { path.path.segments.last_mut().map(take_args) } else { None };
        let of_trait = i.trait_.as_ref().map(|(_, path, _)| path.to_token_stream().to_string());
        Self { name: ty.to_token_stream().to_string(), args: args.unwrap_or_default(), of_trait }
    }

    /// The names in the path of a call. The arguments of the function itself are left out.
    fn of_call(path: &syn::Path) -> Vec<Self> {
        let mut parts: Vec<Self> = path
            .segments
            .iter()
            .cloned()
            .map(|mut segment| {
                let args = take_args(&mut segment);
                Self { args, ..Self::named(segment.ident.to_string()) }
            })
            .collect();
        if let Some(function) = parts.last_mut() {
            function.args.clear();
        }
        parts
    }

    /// Whether a call that names `called` surely means this one. The types of a call without arguments are inferred, and
    /// another file can have an `impl` for other arguments than those here.
    fn is_called(&self, called: &Self) -> bool {
        let args = if called.args.is_empty() {
            self.args.iter().all(|arg| arg == "_")
        } else {
            self.args.len() == called.args.len() && self.args.iter().zip(&called.args).all(|(arg, called)| arg == "_" || arg == called)
        };
        self.name == called.name && args
    }
}

/// The name of a type or constant parameter.
fn parameter(param: &syn::GenericParam) -> Option<String> {
    match param {
        syn::GenericParam::Type(param) => Some(param.ident.to_string()),
        syn::GenericParam::Const(param) => Some(param.ident.to_string()),
        syn::GenericParam::Lifetime(_) => None,
    }
}

/// Takes the arguments in `<..>` out of a segment of a path.
fn take_args(segment: &mut syn::PathSegment) -> Vec<String> {
    match std::mem::take(&mut segment.arguments) {
        syn::PathArguments::AngleBracketed(args) => args.args.iter().map(|arg| arg.to_token_stream().to_string()).collect(),
        _ => Vec::new(),
    }
}

/// Puts `_` in the place of the parameters with these names.
struct Parameters(HashSet<String>);

impl VisitMut for Parameters {
    fn visit_type_mut(&mut self, ty: &mut syn::Type) {
        if let syn::Type::Path(path) = ty
            && path.qself.is_none()
            && path.path.get_ident().is_some_and(|name| self.0.contains(&name.to_string()))
        {
            *ty = syn::Type::Infer(syn::TypeInfer { underscore_token: <Token![_]>::default() });
        }
        syn::visit_mut::visit_type_mut(self, ty);
    }
}

/// A call of a function that can be one of the file.
#[derive(PartialEq, Eq, Hash)]
enum Call {
    /// `self.name(..)` or `Self::name(..)`.
    Own(String),
    /// The segments of a path that starts with neither `self`, `super` nor `crate`.
    Path(Vec<Part>),
    /// The segments after `self` and `super` at the start of a path, and the number of `super`.
    Above(usize, Vec<Part>),
}

impl Call {
    fn of(path: &syn::Path) -> Self {
        let mut names = Part::of_call(path);
        if let [of, function] = names.as_slice()
            && of.name == "Self"
        {
            return Self::Own(function.name.clone());
        }
        let start = names.iter().take_while(|part| part.name == "self" || part.name == "super").count();
        if start == 0 {
            return Self::Path(names);
        }
        let rest = names.split_off(start);
        Self::Above(names.iter().filter(|part| part.name == "super").count(), rest)
    }
}

/// A function, or a constant with code in its value.
struct Function {
    /// The names of the modules, types and functions around it, and its own.
    path: Vec<Part>,
    /// How many names of `path` are those of modules.
    modules: usize,
    /// Whether the system of the walk can compile it.
    on_system: bool,
    /// Whether only code in this file can call it.
    file_only: bool,
    places: Vec<Place>,
    /// What its code for that system keeps from other users, itself or through functions of the file.
    guards: Guards,
    /// The calls in its code for that system.
    calls: HashSet<Call>,
    /// The locals and parameters in scope at the current node.
    locals: HashMap<String, Local>,
}

/// What a name in a function stands for while it is in scope.
#[derive(Clone, Copy)]
struct Local {
    /// Whether it holds a `DirBuilder` (`true`) or `OpenOptions` (`false`); `None` for another value.
    builder: Option<bool>,
    /// Whether the code that the system of the walk compiles has it, so that the name is no function of the file or of an
    /// import there.
    on_system: bool,
}

/// The names that a pattern binds, with the constants and variants that it names alone.
#[derive(Default)]
struct Bound(Vec<String>);

impl<'ast> Visit<'ast> for Bound {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.push(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

impl Function {
    /// Whether what it makes is for the user alone on the system of the walk.
    fn is_private(&self, functions: &[Self], what: What) -> bool {
        let covers = |function: &Self| function.guards.cover(what);
        // Code for Unix with no function of its name for Windows has no caller there.
        if self.on_system { covers(self) } else { functions.iter().filter(|other| other.on_system && other.path == self.path).all(covers) }
    }

    /// What the functions keep from others that `call` can reach: what all of them do, when several have the name.
    fn guards_of(&self, call: &Call, functions: &[Self]) -> Guards {
        self.called(call, functions).into_iter().map(|at| functions[at].guards).reduce(Guards::and).unwrap_or_default()
    }

    /// The functions that `call` can reach on the system of the walk, as places in `functions`.
    fn called(&self, call: &Call, functions: &[Self]) -> Vec<usize> {
        let reach = |is_it: &dyn Fn(&[Part]) -> bool| {
            let found: Vec<usize> =
                functions.iter().enumerate().filter(|(_, other)| other.on_system && is_it(&other.path)).map(|(at, _)| at).collect();
            (!found.is_empty()).then_some(found)
        };
        let found = match call {
            Call::Own(name) => {
                let [around @ .., own, _] = self.path.as_slice() else { return Vec::new() };
                let method = |path: &[Part]| matches!(path, [.., of, last] if last.name == *name && of.is_called(own));
                // The type's own module first. A child module can add methods to the type, and another type can have its name.
                reach(&|path| method(path) && path.len() == self.path.len() && path.starts_with(around)).or_else(|| reach(&method))
            }
            // The first match from the innermost scope out.
            Call::Path(names) => {
                (0..=self.path.len()).rev().find_map(|depth| reach(&|path| path.starts_with(&self.path[..depth]) && same(&path[depth..], names)))
            }
            // `None` when the path leads out of the file.
            Call::Above(up, names) => self.modules.checked_sub(*up).and_then(|depth| {
                reach(&|path| path.len() == depth + names.len() && path[..depth] == self.path[..depth] && same(&path[depth..], names))
            }),
        };
        found.unwrap_or_default()
    }
}

/// Whether the parts of a function's path are the names of a call's path.
fn same(parts: &[Part], names: &[Part]) -> bool {
    parts.len() == names.len() && parts.iter().zip(names).all(|(part, name)| part.is_called(name))
}

/// Gives each function the guards of the functions it calls.
fn follow_calls(functions: &mut [Function]) {
    loop {
        let guards: Vec<Guards> = functions
            .iter()
            .map(|function| function.calls.iter().fold(function.guards, |guards, call| guards.or(function.guards_of(call, functions))))
            .collect();
        let mut changed = false;
        for (function, guards) in functions.iter_mut().zip(guards) {
            changed |= function.guards != guards;
            function.guards = guards;
        }
        if !changed {
            return;
        }
    }
}

/// Whether each function checks an existing access list. For a function local to this file, all its callers can check.
fn checked_with_callers(functions: &[Function]) -> Vec<bool> {
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); functions.len()];
    for (at, function) in functions.iter().enumerate() {
        for called in function.calls.iter().flat_map(|call| function.called(call, functions)) {
            if functions[called].file_only {
                callers[called].push(at);
            }
        }
    }
    let mut checked: Vec<bool> = functions.iter().map(|function| function.guards.existing).collect();
    loop {
        let found = (0..functions.len()).find(|&at| !checked[at] && !callers[at].is_empty() && callers[at].iter().all(|&caller| checked[caller]));
        let Some(at) = found else { return checked };
        checked[at] = true;
    }
}

/// The names that a file's imports and constants declare outside test code, wherever they are in the file.
#[derive(Default)]
struct Names {
    /// The names that imports give [`MODULES`].
    modules: HashSet<String>,
    /// The names that imports give the functions of [`MODULES`], with the function; `*` for a glob import.
    functions: HashMap<String, String>,
    /// The values of the constants that can be a mode.
    modes: HashMap<String, BTreeSet<u32>>,
    /// The constants with their values as written.
    constants: Vec<(String, Expr)>,
}

impl Names {
    fn of(tree: &syn::File) -> Self {
        let mut names = Self::default();
        names.visit_file(tree);
        // A constant can name one that is declared after it, so each pass resolves one more step.
        for _ in 0..names.constants.len() {
            let mut modes: HashMap<String, BTreeSet<u32>> = HashMap::new();
            for (name, value) in &names.constants {
                modes.entry(name.clone()).or_default().extend(names.values(value));
            }
            if modes == names.modes {
                break;
            }
            names.modes = modes;
        }
        names
    }

    /// What a path keeps from other users on `system`, when it names one of its functions.
    fn guards(&self, path: &syn::Path, system: System) -> Option<Guards> {
        let mut segments = path.segments.iter().rev().map(|segment| segment.ident.to_string());
        let name = segments.next()?;
        let name = match segments.next() {
            Some(module) if MODULES.contains(&&*module) || self.modules.contains(&module) => name,
            Some(_) => return None,
            None => match self.functions.get(&name) {
                Some(function) => function.clone(),
                None if self.functions.contains_key("*") => name,
                None => return None,
            },
        };
        system.guards().iter().find(|(guard, _)| *guard == name).map(|(_, guards)| *guards)
    }

    /// Possible permission bits from integer literals in any radix, constants in the file, and bit operators.
    fn values(&self, mode: &Expr) -> BTreeSet<u32> {
        let last = |block: &syn::Block| if let Some(Stmt::Expr(value, None)) = block.stmts.last() { self.values(value) } else { BTreeSet::new() };
        match peel(mode) {
            Expr::Lit(syn::ExprLit { lit: Lit::Int(lit), .. }) => lit.base10_parse::<u32>().into_iter().map(|bits| bits & PERMISSIONS).collect(),
            Expr::Path(path) => path.path.segments.last().and_then(|name| self.modes.get(&name.ident.to_string())).cloned().unwrap_or_default(),
            Expr::Cast(cast) => self.values(&cast.expr),
            Expr::Unary(unary) if matches!(unary.op, UnOp::Not(_)) => self.values(&unary.expr).into_iter().map(|bits| !bits & PERMISSIONS).collect(),
            Expr::Binary(binary) => {
                let (left, right) = (self.values(&binary.left), self.values(&binary.right));
                let with = |of: fn(u32, u32) -> u32| left.iter().flat_map(|a| right.iter().map(move |b| of(*a, *b))).collect();
                match binary.op {
                    // `mode & 0o700` has no other bits than these, whatever `mode` is.
                    BinOp::BitAnd(_) if left.is_empty() => right,
                    BinOp::BitAnd(_) if right.is_empty() => left,
                    BinOp::BitAnd(_) => with(|a, b| a & b),
                    BinOp::BitOr(_) => with(|a, b| a | b),
                    BinOp::BitXor(_) => with(|a, b| a ^ b),
                    _ => BTreeSet::new(),
                }
            }
            Expr::Block(block) => last(&block.block),
            Expr::If(choice) => {
                let other = choice.else_branch.as_ref().map(|(_, other)| self.values(other)).unwrap_or_default();
                last(&choice.then_branch).into_iter().chain(other).collect()
            }
            Expr::Match(choice) => choice.arms.iter().flat_map(|arm| self.values(&arm.body)).collect(),
            _ => BTreeSet::new(),
        }
    }

    /// The first value of a mode that lets the owner alone read or write.
    fn private_mode(&self, mode: &Expr) -> Option<u32> {
        self.values(mode).into_iter().find(|bits| bits & 0o600 != 0 && bits & OTHERS == 0)
    }

    /// Whether an expression takes the bits for the group and others out of the mode of a file, as in
    /// `meta.mode() & 0o077`.
    fn is_access_of_others(&self, e: &Expr) -> bool {
        let Expr::Binary(syn::ExprBinary { left, op: BinOp::BitAnd(_), right, .. }) = peel(e) else { return false };
        [(left, right), (right, left)].into_iter().any(|(mode, mask)| reads_mode(mode) && self.values(mask).contains(&OTHERS))
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        for (parent, name, local) in imports(&item.tree, "") {
            // `use owner_only::{self as private}` gives the module a name too.
            if MODULES.contains(&&*name) || (MODULES.contains(&&*parent) && name == "self" && local != "self") {
                self.modules.insert(local);
            } else if MODULES.contains(&&*parent) {
                self.functions.insert(local, name);
            }
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.constants.push((item.ident.to_string(), (*item.expr).clone()));
        visit::visit_item_const(self, item);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if !for_tests(&item.attrs) {
            self.constants.push((item.ident.to_string(), item.expr.clone()));
            visit::visit_impl_item_const(self, item);
        }
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        if let Some((_, value)) = &item.default
            && !for_tests(&item.attrs)
        {
            self.constants.push((item.ident.to_string(), value.clone()));
            visit::visit_trait_item_const(self, item);
        }
    }
}

/// Whether an expression reads a mode by method or through `PermissionsExt` or `MetadataExt`.
fn reads_mode(e: &Expr) -> bool {
    match peel(e) {
        Expr::MethodCall(call) => call.method == "mode" && call.args.is_empty(),
        Expr::Call(call) if call.args.len() == 1 => {
            let Expr::Path(path) = &*call.func else { return false };
            let mut segments = path.path.segments.iter().rev();
            segments.next().is_some_and(|name| name.ident == "mode")
                && segments.next().is_some_and(|owner| owner.ident == "PermissionsExt" || owner.ident == "MetadataExt")
        }
        Expr::Cast(cast) => reads_mode(&cast.expr),
        _ => false,
    }
}

/// Whether code names the builder of a folder (`true`) or the options of a file (`false`).
fn builder_in(code: &impl ToTokens) -> Option<bool> {
    let text = code.to_token_stream().to_string();
    if text.contains("DirBuilder") {
        Some(true)
    } else if text.contains("OpenOptions") {
        Some(false)
    } else {
        None
    }
}

struct Walk<'a> {
    names: &'a Names,
    /// The system whose code is read.
    system: System,
    /// Whether that system can compile the current node, as far as the `cfg` attributes in the file tell.
    on_system: bool,
    /// The same for Windows, which has no modes.
    on_windows: bool,
    /// The names of the modules, types and functions around the current node.
    scope: Vec<Part>,
    /// How many names of `scope` are those of modules.
    modules: usize,
    functions: Vec<Function>,
    /// The function that the current node is in.
    current: Option<usize>,
}

impl Walk<'_> {
    /// Runs a walk over what has the attributes `attrs`, unless it is test code.
    fn under(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        if for_tests(attrs) {
            return;
        }
        let around = (self.on_system, self.on_windows);
        self.on_system &= !attrs.iter().any(|attr| self.system.is_left_out_by(attr));
        self.on_windows &= !attrs.iter().any(|attr| System::Windows.is_left_out_by(attr));
        walk(self);
        (self.on_system, self.on_windows) = around;
    }

    fn within(&mut self, part: Part, walk: impl FnOnce(&mut Self)) {
        self.scope.push(part);
        walk(self);
        self.scope.pop();
    }

    /// Runs a walk over the code of a function, or over the value of a constant.
    fn code_of(&mut self, name: &syn::Ident, file_only: bool, walk: impl FnOnce(&mut Self)) {
        self.within(Part::named(name.to_string()), |calls| {
            let around = calls.current.replace(calls.functions.len());
            calls.functions.push(Function {
                path: calls.scope.clone(),
                modules: calls.modules,
                on_system: calls.on_system,
                file_only,
                places: Vec::new(),
                guards: Guards::default(),
                calls: HashSet::new(),
                locals: HashMap::new(),
            });
            walk(calls);
            calls.current = around;
        });
    }

    fn function(&mut self, sig: &Signature, block: &syn::Block, file_only: bool) {
        self.code_of(&sig.ident, file_only, |walk| {
            for input in &sig.inputs {
                if let syn::FnArg::Typed(input) = input {
                    walk.binds(&input.pat, builder_in(&input.ty));
                }
            }
            walk.visit_block(block);
        });
    }

    fn current(&mut self) -> Option<&mut Function> {
        self.functions.get_mut(self.current?)
    }

    /// Brings the names of `pat` into scope. A pattern that is one name holds `builder`, and the parts of another one none.
    fn binds(&mut self, pat: &syn::Pat, builder: Option<bool>) {
        // The Windows walk still needs builders from code that only Unix compiles.
        if self.system == System::MacOs && !self.on_system {
            return;
        }
        let builder = builder.filter(|_| bound_name(pat).is_some());
        let mut names = Bound::default();
        names.visit_pat(pat);
        let here = self.on_system;
        let Some(function) = self.current() else { return };
        for name in names.0 {
            // Keep tracking whether the name hides a function on this system.
            let on_system = here || function.locals.get(&name).is_some_and(|before| before.on_system);
            function.locals.insert(name, Local { builder, on_system });
        }
    }

    /// Runs a walk whose names go out of scope at its end.
    fn scoped(&mut self, walk: impl FnOnce(&mut Self)) {
        let locals = self.current().map(|function| function.locals.clone());
        walk(self);
        if let (Some(locals), Some(function)) = (locals, self.current()) {
            function.locals = locals;
        }
    }

    /// Whether `path` is a local in the code for the system, which hides a function with its name.
    fn is_local(&mut self, path: &syn::Path) -> bool {
        let Some(name) = path.get_ident().map(ToString::to_string) else { return false };
        self.current().is_some_and(|function| function.locals.get(&name).is_some_and(|local| local.on_system))
    }

    /// Whether a value builds a folder or opens a file.
    fn builder(&mut self, value: &Expr) -> Option<bool> {
        let mut start = peel(value);
        while let Expr::MethodCall(call) = start {
            start = peel(&call.receiver);
        }
        if let Expr::Path(path) = start
            && let Some(name) = path.path.get_ident()
        {
            return self.current()?.locals.get(&name.to_string())?.builder;
        }
        builder_in(start)
    }

    /// Reads a call that sets `mode`, for a folder when `folder` says so.
    fn sets_mode(&mut self, folder: Option<bool>, mode: &Expr, span: Span) {
        if self.has_modes()
            && let Some(bits) = self.names.private_mode(mode)
            && let Some(function) = self.current()
        {
            // The owner opens a folder with the execute bit, and few files have it.
            let what = if folder.unwrap_or(bits & 0o100 != 0) { What::Folder } else { What::File };
            function.places.push(Place { what, span });
        }
    }

    /// Whether the current node is code for Unix that can matter to the system. `mode` is there on Unix only: without a
    /// `cfg` around the node, the whole file is for Unix systems that the file does not name.
    fn has_modes(&self) -> bool {
        !self.on_windows && (self.system == System::Windows || self.on_system)
    }

    fn calls(&mut self, call: Call) {
        if self.on_system
            && let Some(function) = self.current()
        {
            function.calls.insert(call);
        }
    }
}

impl<'ast> Visit<'ast> for Walk<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        self.under(item_attrs(item), |walk| visit::visit_item(walk, item));
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        self.modules += 1;
        self.within(Part::named(m.ident.to_string()), |walk| visit::visit_item_mod(walk, m));
        self.modules -= 1;
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.within(Part::of_impl(i), |walk| visit::visit_item_impl(walk, i));
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        let args = i.generics.params.iter().filter_map(parameter).map(|_| "_".to_owned()).collect();
        self.within(Part { args, ..Part::named(i.ident.to_string()) }, |walk| visit::visit_item_trait(walk, i));
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.function(&f.sig, &f.block, matches!(f.vis, syn::Visibility::Inherited));
    }

    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        self.code_of(&i.ident, false, |walk| walk.visit_expr(&i.expr));
    }

    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        self.code_of(&i.ident, false, |walk| walk.visit_expr(&i.expr));
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        let file_only = matches!(f.vis, syn::Visibility::Inherited) && self.scope.last().is_some_and(|part| part.of_trait.is_none());
        self.under(&f.attrs, |walk| walk.function(&f.sig, &f.block, file_only));
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if let Some(block) = &f.default {
            self.under(&f.attrs, |walk| walk.function(&f.sig, block, false));
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.scoped(|walk| visit::visit_block(walk, block));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.scoped(|walk| {
            for input in &closure.inputs {
                let builder = if let syn::Pat::Type(typed) = input { builder_in(&typed.ty) } else { None };
                walk.binds(input, builder);
            }
            walk.visit_expr(&closure.body);
        });
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, e);
        self.binds(&e.pat, None);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.scoped(|walk| {
            walk.visit_expr(&e.cond);
            walk.visit_block(&e.then_branch);
        });
        // The names of an `if let` are not in scope here.
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.scoped(|walk| visit::visit_expr_while(walk, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.scoped(|walk| {
            walk.binds(&e.pat, None);
            walk.visit_block(&e.body);
        });
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.under(stmt_attrs(stmt), |walk| visit::visit_stmt(walk, stmt));
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let typed = if let syn::Pat::Type(typed) = &local.pat { builder_in(&typed.ty) } else { None };
        let builder = typed.or_else(|| local.init.as_ref().and_then(|init| self.builder(&init.expr)));
        // Another name of a function, as in `let open = open;`, counts as a call of it.
        if let Some(Expr::Path(value)) = local.init.as_ref().map(|init| peel(&init.expr))
            && !self.is_local(&value.path)
        {
            self.calls(Call::of(&value.path));
        }
        self.binds(&local.pat, builder);
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        self.under(expr_attrs(e), |walk| visit::visit_expr(walk, e));
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.under(&arm.attrs, |walk| {
            walk.scoped(|walk| {
                walk.binds(&arm.pat, None);
                visit::visit_arm(walk, arm);
            });
        });
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.under(&field.attrs, |walk| visit::visit_field_value(walk, field));
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == "mode"
            && let (Some(mode), 1) = (e.args.first(), e.args.len())
        {
            let folder = self.builder(&e.receiver);
            self.sets_mode(folder, mode, e.method.span());
        }
        if matches!(&*e.receiver, Expr::Path(p) if p.path.is_ident("self")) {
            self.calls(Call::Own(e.method.to_string()));
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Expr::Path(function) = &*e.func {
            let names: Vec<String> = function.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
            match names.as_slice() {
                // `OpenOptionsExt::mode(&mut options, 0o600)`.
                [.., owner, name] if name == "mode" && ["OpenOptionsExt", "DirBuilderExt"].contains(&owner.as_str()) => {
                    if let Some(mode) = e.args.get(1) {
                        self.sets_mode(Some(owner == "DirBuilderExt"), mode, e.func.span());
                    }
                }
                _ if self.is_local(&function.path) => {}
                _ => self.calls(Call::of(&function.path)),
            }
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        if self.system == System::MacOs
            && self.has_modes()
            && matches!(e.op, BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Gt(_) | BinOp::Ge(_) | BinOp::Lt(_) | BinOp::Le(_))
            && [&e.left, &e.right].into_iter().any(|side| self.names.is_access_of_others(side))
            && let Some(function) = self.current()
        {
            function.places.push(Place { what: What::Existing, span: e.span() });
        }
        visit::visit_expr_binary(self, e);
    }

    // Also a function passed on as a value, as in `create_within(path, owner_only::create_private_file)`.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if self.on_system
            && !self.is_local(&e.path)
            && let Some(guards) = self.names.guards(&e.path, self.system)
            && let Some(function) = self.current()
        {
            function.guards = function.guards.or(guards);
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // These make text or tokens of their arguments.
        if mac.path.segments.last().is_some_and(|name| ["stringify", "quote", "quote_spanned"].iter().any(|quoting| name.ident == quoting)) {
            return;
        }
        for arg in macro_args(mac) {
            Walk::visit_expr(self, &arg);
        }
    }
}
