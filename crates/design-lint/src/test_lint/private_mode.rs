//! `file/private-mode`: files and folders that are made for the user alone by their mode, and with their folder's access
//! list on Windows or macOS.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use proc_macro2::Span;
use quote::ToTokens;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::visit_mut::VisitMut;
use syn::{Attribute, BinOp, Expr, ExprCall, ExprMethodCall, Item, Lit, Macro, Signature, Stmt, Token, UnOp};

use super::{PRIVATE_MODE, finding, is_test_fn, macro_args, peel};
use crate::harness::is_quoting;
use crate::report::Finding;
use crate::rules::is_test_support_attr;
use crate::systems::{System, Systems};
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

/// The methods that call their last argument before they return, whatever type of the standard library they are of;
/// `map_or_else` calls one of its two.
const CALLS_AT_ONCE: [&str; 7] = ["all", "any", "is_none_or", "is_ok_and", "is_some_and", "map_or", "map_or_else"];

/// The types and the trait of the standard library that have [`CALLS_AT_ONCE`]. A call by path, such as
/// `Result::is_ok_and(found, check)`, has to name one of them.
const STANDARD_TYPES: [&str; 3] = ["Iterator", "Option", "Result"];

/// The module of the standard library whose `Result` is often named by its path.
const IO: &str = "io";

/// The crates of the standard library whose paths lead to [`STANDARD_TYPES`].
const ROOTS: [&str; 2] = ["std", "core"];

/// The bits of a mode for the group and others.
const OTHERS: u32 = 0o077;

/// The bits of a mode for the owner, the group and others.
const PERMISSIONS: u32 = 0o777;

/// Whether the attributes make code test code or test support.
fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

/// Whether a file can hold a finding. `systems` are those that compile it, by the declarations of its module.
pub(super) fn applies(src: &str, systems: Systems) -> bool {
    src.contains("mode") && (src.contains("cfg") || !systems.has(System::Windows))
}

/// The findings of a file that ships. `systems` are those that compile it, by the declarations of its module.
pub(super) fn check(tree: &syn::File, systems: Systems) -> Vec<Finding> {
    let names = Names::of(tree);
    // One place can be open to others on both systems, and it gets one finding.
    let mut open: BTreeMap<(usize, usize), (&Place, Vec<System>)> = BTreeMap::new();
    let walked = [System::Windows, System::MacOs].map(|system| (system, functions(tree, &names, system, systems)));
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

/// The functions of a file that `systems` compile, with what they do on `system`.
fn functions(tree: &syn::File, names: &Names, system: System, systems: Systems) -> Vec<Function> {
    let mut walk = Walk {
        names,
        system,
        systems,
        has_bounds: false,
        scope: Vec::new(),
        modules: 0,
        bounds: BTreeSet::new(),
        functions: Vec::new(),
        current: None,
    };
    walk.under(&tree.attrs, |walk| visit::visit_file(walk, tree));
    let mut functions = walk.functions;
    follow_calls(&mut functions);
    functions
}

/// The functions of [`MODULES`] that count on a system. [`System::Unix`] only tells which code has modes and is not
/// checked by itself.
fn guards_on(system: System) -> &'static [(&'static str, Guards)] {
    match system {
        System::Windows => &WINDOWS_GUARDS,
        System::MacOs | System::Unix => &MACOS_GUARDS,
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
                        (System::MacOs | System::Unix, true) => {
                            "on macOS it also gets the access control list of its folder, so make it there with \
                             `create_private_dir_where_kept` of `craft_owner_only`"
                        }
                        (System::MacOs | System::Unix, false) => {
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
    /// The arguments of a type or a trait. A parameter of its `impl` is a [`placeholder`].
    args: Vec<String>,
    /// The trait of an `impl Trait for Type`.
    of_trait: Option<String>,
    /// Whether it is an `impl` or a trait. A name alone never means a function in one.
    has_methods: bool,
}

impl Part {
    fn named(name: String) -> Self {
        Self { name, args: Vec::new(), of_trait: None, has_methods: false }
    }

    fn of_trait(i: &syn::ItemTrait) -> Self {
        let args = i.generics.params.iter().filter_map(parameter).enumerate().map(|(number, _)| placeholder(number)).collect();
        Self { args, has_methods: true, ..Self::named(i.ident.to_string()) }
    }

    /// The name of an `impl`, which is that of its type, and its bounds.
    fn of_impl(i: &syn::ItemImpl) -> (Self, BTreeSet<String>) {
        let mut ty = (*i.self_ty).clone();
        let mut parameters = Parameters { numbers: i.generics.params.iter().filter_map(parameter).map(|name| (name, None)).collect(), next: 0 };
        // The type comes first, so that the parameters of two `impl` with the same arguments have the same numbers.
        parameters.visit_type_mut(&mut ty);
        let args = if let syn::Type::Path(path) = &mut ty { path.path.segments.last_mut().map(take_args) } else { None };
        let of_trait = i.trait_.as_ref().map(|(_, path, _)| path.to_token_stream().to_string());
        let part = Self { name: ty.to_token_stream().to_string(), args: args.unwrap_or_default(), of_trait, has_methods: true };
        (part, parameters.bounds(&i.generics))
    }

    /// The names in the path of a call. The arguments of the function itself are left out.
    fn of_call(path: &syn::Path) -> Vec<Self> {
        let mut path = path.clone();
        Parameters::default().visit_path_mut(&mut path);
        let mut parts: Vec<Self> = path
            .segments
            .into_iter()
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

    /// Whether a call that names `called` can mean this one by its name and arguments: `None` when it can't, else whether
    /// it surely does. The types of a call without arguments are inferred, and another file can have an `impl` for other
    /// arguments than those here. A parameter that is there twice takes one type only. One inside an argument, as in
    /// `Vec<T>`, can take what is in its place.
    fn takes(&self, called: &Self) -> Option<bool> {
        if self.name != called.name {
            return None;
        }
        if called.args.is_empty() {
            let distinct: HashSet<&String> = self.args.iter().collect();
            return Some(distinct.len() == self.args.len() && self.args.iter().all(|arg| is_placeholder(arg)));
        }
        if self.args.len() != called.args.len() {
            return None;
        }
        let is_inferred = |arg: &str| arg.split(' ').any(|token| token == "_");
        let mut given: HashMap<&str, &str> = HashMap::new();
        let mut surely = true;
        for (arg, value) in self.args.iter().zip(&called.args) {
            if !is_placeholder(arg) {
                if arg != value {
                    if !can_be_same(arg, value, |arg, value| is_placeholder(arg) || value == "_") {
                        return None;
                    }
                    surely = false;
                }
            } else if let Some(before) = given.insert(arg, value) {
                if is_inferred(before) || is_inferred(value) {
                    surely = false;
                } else if before != value {
                    return None;
                }
            }
        }
        Some(surely)
    }

    /// Whether a call that names `called` can mean this one.
    fn is_called(&self, called: &Self) -> bool {
        self.takes(called).is_some()
    }

    /// Whether this one and `other` can have the same method on two systems, for some arguments. What a parameter that is
    /// there twice takes has to be the same in both places.
    fn is_counterpart(&self, other: &Self) -> bool {
        let fits = |one: &str, other: &str| can_be_same(one, other, |one, other| is_placeholder(one) || is_placeholder(other));
        let pairs: Vec<(&String, &String)> = self.args.iter().zip(&other.args).collect();
        let agrees = |&(one, other): &(&String, &String)| {
            fits(one, other)
                && pairs.iter().all(|&(first, second)| {
                    (one != first || !is_placeholder(one) || fits(other, second)) && (other != second || !is_placeholder(other) || fits(one, first))
                })
        };
        self.name == other.name && self.of_trait == other.of_trait && self.args.len() == other.args.len() && pairs.iter().all(agrees)
    }
}

/// Whether two arguments can be the same type. They are compared from both ends up to the first difference, and `is_open`
/// tells whether one of the two tokens there stands for any type. What is between two such places is not compared.
fn can_be_same(one: &str, other: &str, is_open: impl Fn(&str, &str) -> bool) -> bool {
    let bare = |token: &'_ str| token.trim_matches(['(', ')', '[', ']']).to_owned();
    let fits = |pair: Option<(&str, &str)>| pair.is_none_or(|(one, other)| is_open(&bare(one), &bare(other)));
    fits(one.split(' ').zip(other.split(' ')).find(|(one, other)| one != other))
        && fits(one.split(' ').rev().zip(other.split(' ').rev()).find(|(one, other)| one != other))
}

/// How the name of a parameter starts in the arguments of an `impl` or a trait, before its number. Not a name that code
/// has.
const PLACEHOLDER: &str = "__parameter_of_an_impl_";

/// What stands for the parameter with this number. It takes every argument.
fn placeholder(number: usize) -> String {
    format!("{PLACEHOLDER}{number}")
}

fn is_placeholder(arg: &str) -> bool {
    arg.strip_prefix(PLACEHOLDER).is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit()))
}

/// The name of a type or constant parameter.
fn parameter(param: &syn::GenericParam) -> Option<String> {
    match param {
        syn::GenericParam::Type(param) => Some(param.ident.to_string()),
        syn::GenericParam::Const(param) => Some(param.ident.to_string()),
        syn::GenericParam::Lifetime(_) => None,
    }
}

/// Takes the arguments in `<..>` out of a segment of a path. A lifetime is left out.
fn take_args(segment: &mut syn::PathSegment) -> Vec<String> {
    match std::mem::take(&mut segment.arguments) {
        syn::PathArguments::AngleBracketed(args) => {
            args.args.iter().filter(|arg| !matches!(arg, syn::GenericArgument::Lifetime(_))).map(|arg| arg.to_token_stream().to_string()).collect()
        }
        _ => Vec::new(),
    }
}

/// Puts a [`placeholder`] in the place of the parameters of an `impl`, numbered in the order in which they are found, and
/// makes all lifetimes the same: no two methods of one name differ in the lifetimes of their type alone.
#[derive(Default)]
struct Parameters {
    numbers: HashMap<String, Option<usize>>,
    next: usize,
}

impl Parameters {
    /// The placeholder of the parameter `name`; `None` for another name.
    fn placeholder(&mut self, name: &str) -> Option<String> {
        let number = self.numbers.get_mut(name)?;
        let number = *number.get_or_insert_with(|| {
            self.next += 1;
            self.next - 1
        });
        Some(placeholder(number))
    }

    /// The bounds that can keep an `impl` with these generics from some arguments, each with its type. A lifetime or
    /// `?Sized` does not.
    fn bounds(&mut self, generics: &syn::Generics) -> BTreeSet<String> {
        let mut bounds = BTreeSet::new();
        for param in generics.type_params() {
            let of = self.placeholder(&param.ident.to_string()).unwrap_or_default();
            self.add_bounds(&of, &param.bounds, &mut bounds);
        }
        for predicate in generics.where_clause.iter().flat_map(|clause| &clause.predicates) {
            if let syn::WherePredicate::Type(predicate) = predicate {
                let mut of = predicate.bounded_ty.clone();
                self.visit_type_mut(&mut of);
                self.add_bounds(&of.to_token_stream().to_string(), &predicate.bounds, &mut bounds);
            }
        }
        bounds
    }

    fn add_bounds(&mut self, of: &str, bounds: &Punctuated<syn::TypeParamBound, Token![+]>, found: &mut BTreeSet<String>) {
        for bound in bounds {
            if matches!(bound, syn::TypeParamBound::Lifetime(_))
                || matches!(bound, syn::TypeParamBound::Trait(bound) if matches!(bound.modifier, syn::TraitBoundModifier::Maybe(_)))
            {
                continue;
            }
            let mut bound = bound.clone();
            self.visit_type_param_bound_mut(&mut bound);
            found.insert(format!("{of} : {}", bound.to_token_stream()));
        }
    }
}

impl VisitMut for Parameters {
    fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
        lifetime.ident = syn::Ident::new("_", lifetime.ident.span());
    }

    fn visit_type_reference_mut(&mut self, reference: &mut syn::TypeReference) {
        reference.lifetime = None;
        syn::visit_mut::visit_type_reference_mut(self, reference);
    }

    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        if path.leading_colon.is_none()
            && let Some(first) = path.segments.first_mut()
            && first.arguments.is_none()
            && let Some(name) = self.placeholder(&first.ident.to_string())
        {
            first.ident = syn::Ident::new(&name, first.ident.span());
        }
        syn::visit_mut::visit_path_mut(self, path);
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
    /// Its place among the functions of the file.
    at: usize,
    /// The names of the modules, types and functions around it, and its own.
    path: Vec<Part>,
    /// How many names of `path` are those of modules.
    modules: usize,
    /// How it takes `self`, such as `& self`.
    receiver: Option<String>,
    /// Whether the `impl` around it has bounds, `?Sized` included, so that it can be for other arguments than another one.
    has_bounds: bool,
    /// The bounds of the `impl` whose method it is, each with its type.
    bounds: BTreeSet<String>,
    /// Whether the system of the walk can compile it.
    on_system: bool,
    /// Whether this is a free function with no `pub` and no other name whose callers can supply the check.
    file_only: bool,
    places: Vec<Place>,
    /// What its code for that system keeps from other users, itself or through functions of the file.
    guards: Guards,
    /// The calls in its code for that system.
    calls: HashSet<Call>,
    /// The functions its code gives to one of [`CALLS_AT_ONCE`].
    passed: HashSet<Call>,
    /// The functions its code names as other values, which any code can call later.
    references: HashSet<Call>,
    /// The locals and parameters in scope at the current node.
    locals: HashMap<String, Local>,
}

/// What a name in a function stands for while it is in scope.
#[derive(Clone, Copy)]
struct Local {
    /// Whether it holds a `DirBuilder` (`true`) or `OpenOptions` (`false`) on Unix; `None` for another value.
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
        if self.on_system {
            return covers(self);
        }
        // Code for Unix with no function of its name for Windows has no caller there.
        let is_counterpart =
            |other: &Self| self.path.len() == other.path.len() && self.path.iter().zip(&other.path).all(|(part, other)| part.is_counterpart(other));
        functions.iter().filter(|other| other.on_system && is_counterpart(other)).all(covers)
    }

    /// Whether it is in an `impl Trait for Type`.
    fn is_of_trait(&self) -> bool {
        matches!(self.path.as_slice(), [.., of, _] if of.of_trait.is_some())
    }

    /// Whether `call` in the code of `caller`, which can mean this function by its path, means it for sure. An `impl` with
    /// bounds is not there for every argument, and this rule does not read which types have a trait. The bounds of the
    /// caller's own `impl` hold in its code.
    fn is_surely_called(&self, call: &Call, caller: &Self) -> bool {
        match call {
            Call::Own(_) => {
                let ([.., of, _], [.., own, _]) = (self.path.as_slice(), caller.path.as_slice()) else { return false };
                of.takes(own) == Some(true) && (self.bounds.is_empty() || of.args == own.args && self.bounds.is_subset(&caller.bounds))
            }
            Call::Path(names) | Call::Above(_, names) => {
                self.bounds.is_empty() && self.path.iter().rev().zip(names.iter().rev()).all(|(part, name)| part.takes(name) == Some(true))
            }
        }
    }

    /// What the functions keep from others that `call` can reach: what all of them do, when several have the name, and
    /// nothing when it is not sure that the call means one of them.
    fn guards_of(&self, call: &Call, functions: &[Self]) -> Guards {
        let found = self.called(call, functions);
        if !found.iter().any(|function| function.is_surely_called(call, self)) {
            return Guards::default();
        }
        found.into_iter().map(|function| function.guards).reduce(Guards::and).unwrap_or_default()
    }

    /// The functions that `call` can reach on the system of the walk.
    fn called<'a>(&self, call: &Call, functions: &'a [Self]) -> Vec<&'a Self> {
        let reach =
            |is_it: &dyn Fn(&[Part]) -> bool| -> Vec<&'a Self> { functions.iter().filter(|other| other.on_system && is_it(&other.path)).collect() };
        let surely = |function: &Self| function.is_surely_called(call, self);
        match call {
            Call::Own(name) => self.own_methods(reach(&|path| matches!(path, [.., last] if last.name == *name)), surely),
            // The first match from the innermost scope out. The methods of an `impl` are not in the scope of its code.
            Call::Path(names) => (0..=self.path.len())
                .rev()
                .filter(|depth| !self.path[..*depth].last().is_some_and(|scope| scope.has_methods))
                .map(|depth| reach(&|path| path.starts_with(&self.path[..depth]) && same(&path[depth..], names)))
                .find(|found| !found.is_empty())
                .map_or_else(Vec::new, |found| inherent_or_all(found, surely)),
            // Nothing when the path leads out of the file.
            Call::Above(up, names) => self.modules.checked_sub(*up).map_or_else(Vec::new, |depth| {
                let is_it = |path: &[Part]| path.len() == depth + names.len() && path[..depth] == self.path[..depth] && same(&path[depth..], names);
                inherent_or_all(reach(&is_it), surely)
            }),
        }
    }

    /// Those of `named`, functions with the name of a call of `self` or `Self`, that the call can mean. `surely` tells of one
    /// whether the call means it for sure.
    fn own_methods<'a>(&self, named: Vec<&'a Self>, surely: impl Fn(&Self) -> bool) -> Vec<&'a Self> {
        let [around @ .., own, _] = self.path.as_slice() else { return Vec::new() };
        let methods = named.into_iter().filter(|other| matches!(other.path.as_slice(), [.., of, _] if of.is_called(own)));
        // The type's own module first. A child module can add methods to the type, and another type can have its name.
        let (mut near, far): (Vec<&Self>, Vec<&Self>) =
            methods.partition(|other| other.path.len() == self.path.len() && other.path.starts_with(around));
        if near.is_empty() {
            near = far;
        } else if near.iter().all(|other| other.is_of_trait()) {
            // A method of the type itself goes before these when it takes `self` in the same way. In a module that is not
            // around this one or in it, the type is taken for another one.
            let related = |other: &Self| other.path.split_last_chunk::<2>().is_some_and(|(at, _)| at.starts_with(around) || around.starts_with(at));
            let inherent = |other: &&Self| !other.is_of_trait() && related(other) && near.iter().any(|method| method.receiver == other.receiver);
            let before: Vec<&Self> = far.into_iter().filter(inherent).collect();
            near.extend(before);
            return near;
        }
        // With another kind of `self`, the method of the trait can be the one that is called.
        if near.windows(2).all(|pair| pair[0].receiver == pair[1].receiver) { inherent_or_all(near, surely) } else { near }
    }
}

/// The methods of the type itself, which a call means before those of its traits; all of `methods` when the call means none
/// of them for sure, or when bounds can leave only the one of a trait for some arguments of the type. A parameter alone is
/// such a bound for a trait's method with an argument in its place, since that one can be a type without a size, such as
/// `str`.
fn inherent_or_all(methods: Vec<&Function>, surely: impl Fn(&Function) -> bool) -> Vec<&Function> {
    let (of_traits, inherent): (Vec<&Function>, Vec<&Function>) = methods.iter().copied().partition(|method| method.is_of_trait());
    let args = |method: &Function| method.path.iter().rev().nth(1).map_or_else(Vec::new, |of| of.args.clone());
    let can_lack_a_size = |of_trait: &&Function| {
        let given = args(of_trait);
        inherent.iter().any(|method| args(method).iter().zip(&given).any(|(arg, given)| is_placeholder(arg) && !is_placeholder(given)))
    };
    let is_sure = inherent.iter().any(|method| surely(method));
    if !is_sure || methods.iter().any(|method| method.has_bounds) || of_traits.iter().any(can_lack_a_size) { methods } else { inherent }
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

/// Whether each function checks an existing access list. For a free function with no `pub`, all callers in this file
/// can supply the check, unless an import gives the function another name or the code keeps it as a value, which other code
/// can call.
fn checked_with_callers(functions: &[Function]) -> Vec<bool> {
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); functions.len()];
    let mut escapes = vec![false; functions.len()];
    for (at, function) in functions.iter().enumerate() {
        for called in function.calls.union(&function.passed).flat_map(|call| function.called(call, functions)) {
            if called.file_only {
                callers[called.at].push(at);
            }
        }
        for named in function.references.iter().flat_map(|call| function.called(call, functions)) {
            escapes[named.at] = true;
        }
    }
    let mut checked: Vec<bool> = functions.iter().map(|function| function.guards.existing).collect();
    loop {
        let is_checked_by_all = |at: usize| !escapes[at] && !callers[at].is_empty() && callers[at].iter().all(|&caller| checked[caller]);
        let found = (0..functions.len()).find(|&at| !checked[at] && is_checked_by_all(at));
        let Some(at) = found else { return checked };
        checked[at] = true;
    }
}

/// The names that a file's imports and constants declare outside test code, wherever they are in the file.
#[derive(Default)]
struct Names {
    /// The imports, each with its whole path and its name in the file, until [`Self::read_imports`] sorts them, and whether
    /// the path starts with `::`.
    imports: Vec<(Vec<String>, String, bool)>,
    /// The names that imports give [`MODULES`], and those of them that the file declares.
    modules: HashSet<String>,
    /// The names of [`MODULES`] that imports give other modules.
    others: HashSet<String>,
    /// The names that imports give `craft_platform`.
    platforms: HashSet<String>,
    /// The names that imports give the functions of [`MODULES`], with the function; `*` for a glob import.
    functions: HashMap<String, String>,
    /// What imports give another name, by its own name without its path. The calls of a function by the other name are not
    /// followed.
    renamed: HashSet<String>,
    /// The names of [`STANDARD_TYPES`], [`IO`] and [`ROOTS`] that the file gives other types and modules, by a declaration, an
    /// import or a type parameter.
    not_standard: HashSet<String>,
    /// Those of [`CALLS_AT_ONCE`] that a type or a trait of the file has as a method of its own, which can keep a function.
    own_methods: HashSet<String>,
    /// The values of the constants that can be a mode, with every bit.
    modes: HashMap<String, BTreeSet<u32>>,
    /// The constants with their values as written.
    constants: Vec<(String, Expr)>,
}

impl Names {
    fn of(tree: &syn::File) -> Self {
        let mut names = Self::default();
        names.visit_file(tree);
        names.read_imports();
        // A constant can name one that is declared after it, so each pass resolves one more step.
        for _ in 0..names.constants.len() {
            let mut modes: HashMap<String, BTreeSet<u32>> = HashMap::new();
            for (name, value) in &names.constants {
                modes.entry(name.clone()).or_default().extend(names.bits(value));
            }
            if modes == names.modes {
                break;
            }
            names.modes = modes;
        }
        names
    }

    /// Sorts the imports by what they name. One can use a name of `craft_platform` that comes after it. The other names
    /// that imports give are not looked up in them: a module can use the name of another one's import for something else.
    fn read_imports(&mut self) {
        let imports = std::mem::take(&mut self.imports);
        self.renamed = imports.iter().filter_map(|(path, local, _)| path.last().filter(|name| *name != local)).cloned().collect();
        self.platforms.extend(imports.iter().filter(|(path, ..)| *path == ["craft_platform"]).map(|(_, local, _)| local.clone()));
        // Whether `std` is another module comes first, and then `io`, since a type can be imported from them.
        let rank = |local: &str| if ROOTS.contains(&local) { 0 } else { 1 + usize::from(local != IO) };
        for at in 0..=2 {
            for (path, local, absolute) in imports.iter().filter(|(_, local, _)| rank(local) == at) {
                let is_root = matches!(path.as_slice(), [root] if ROOTS.contains(&root.as_str()));
                if !is_root && !path.split_last().is_some_and(|(_, module)| self.is_standard(module, *absolute)) {
                    self.declares(local);
                }
            }
        }
        for (path, local, _) in imports {
            let Some((name, module)) = path.split_last() else { continue };
            if MODULES.contains(&name.as_str()) && self.is_of_platform(module) {
                self.modules.insert(local);
            } else if let Some((of, before)) = module.split_last()
                && MODULES.contains(&of.as_str())
                && self.is_of_platform(before)
            {
                self.functions.insert(local, name.clone());
            } else if MODULES.contains(&local.as_str()) {
                self.others.insert(local);
            }
        }
    }

    /// Keeps `name`, which stands for a type or module of another crate or of the file, when it is one of
    /// [`STANDARD_TYPES`], [`IO`] or [`ROOTS`].
    fn declares(&mut self, name: &str) {
        if name == IO || STANDARD_TYPES.contains(&name) || ROOTS.contains(&name) {
            self.not_standard.insert(name.to_owned());
        }
    }

    /// Whether the path of a module is one of the standard library. `absolute`: it starts with `::`, so no name of the file
    /// hides its crate.
    fn is_standard(&self, module: &[String], absolute: bool) -> bool {
        let of_root = |name: &String| ROOTS.contains(&name.as_str()) && (absolute || !self.not_standard.contains(name));
        module.first().is_some_and(of_root) || module == [IO] && !self.not_standard.contains(IO)
    }

    /// Whether a method of the name `name` calls the function that it gets before it returns. A type of the file can have
    /// another method of that name.
    fn is_called_at_once(&self, name: &syn::Ident) -> bool {
        CALLS_AT_ONCE.iter().any(|at_once| name == at_once) && !self.own_methods.contains(&name.to_string())
    }

    /// Keeps the methods of a type or a trait of the file that take a function as one of [`CALLS_AT_ONCE`] does.
    fn has_method(&mut self, sig: &Signature) {
        if CALLS_AT_ONCE.iter().any(|name| sig.ident == name) && sig.receiver().is_some() && sig.inputs.len() > 1 {
            self.own_methods.insert(sig.ident.to_string());
        }
    }

    /// The name of the function that `path` leads to, when it is one of [`CALLS_AT_ONCE`] of [`STANDARD_TYPES`].
    fn calls_at_once<'p>(&self, path: &'p syn::Path) -> Option<&'p syn::Ident> {
        let name = &path.segments.last()?.ident;
        let segments: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let [module @ .., of, function] = segments.as_slice() else { return None };
        let is_standard = if module.is_empty() { !self.not_standard.contains(of) } else { self.is_standard(module, path.leading_colon.is_some()) };
        (is_standard && STANDARD_TYPES.contains(&of.as_str()) && CALLS_AT_ONCE.contains(&function.as_str())).then_some(name)
    }

    /// What a path keeps from other users on `system`, when it names one of its functions.
    fn guards(&self, path: &syn::Path, system: System) -> Option<Guards> {
        let segments: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let (name, module) = segments.split_last()?;
        let name = match module {
            [] => match self.functions.get(name) {
                Some(function) => function,
                None if self.functions.contains_key("*") => name,
                None => return None,
            },
            [alone] if self.others.contains(alone) && !self.modules.contains(alone) => return None,
            _ if self.is_module(module) => name,
            _ => return None,
        };
        guards_on(system).iter().find(|(guard, _)| guard == name).map(|(_, guards)| *guards)
    }

    /// Whether a path is one of [`MODULES`]: in `craft_platform`, or from the start of a path or of the crate. The one of
    /// another module or crate can have functions of the same names that give nothing.
    fn is_module(&self, path: &[String]) -> bool {
        let Some((module, before)) = path.split_last() else { return false };
        (MODULES.contains(&module.as_str()) || self.modules.contains(module)) && self.is_of_platform(before)
    }

    /// Whether the start of a path, before one of [`MODULES`], leads to no other module or crate.
    fn is_of_platform(&self, before: &[String]) -> bool {
        before.iter().all(|part| ["crate", "self", "super", "craft_platform"].contains(&part.as_str()) || self.platforms.contains(part))
    }

    /// Possible permission bits from integer literals in any radix, constants in the file, and bit operators.
    fn values(&self, mode: &Expr) -> BTreeSet<u32> {
        self.bits(mode).into_iter().map(|bits| bits & PERMISSIONS).collect()
    }

    /// The same values with every bit, also those for `setuid` and the type of the file.
    fn bits(&self, mode: &Expr) -> BTreeSet<u32> {
        let last = |block: &syn::Block| if let Some(Stmt::Expr(value, None)) = block.stmts.last() { self.bits(value) } else { BTreeSet::new() };
        match peel(mode) {
            Expr::Lit(syn::ExprLit { lit: Lit::Int(lit), .. }) => lit.base10_parse::<u32>().into_iter().collect(),
            Expr::Path(path) => path.path.segments.last().and_then(|name| self.modes.get(&name.ident.to_string())).cloned().unwrap_or_default(),
            Expr::Cast(cast) => self.bits(&cast.expr),
            Expr::Unary(unary) if matches!(unary.op, UnOp::Not(_)) => self.bits(&unary.expr).into_iter().map(|bits| !bits).collect(),
            Expr::Binary(binary) => {
                let (left, right) = (self.bits(&binary.left), self.bits(&binary.right));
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
                let other = choice.else_branch.as_ref().map(|(_, other)| self.bits(other)).unwrap_or_default();
                last(&choice.then_branch).into_iter().chain(other).collect()
            }
            Expr::Match(choice) => choice.arms.iter().flat_map(|arm| self.bits(&arm.body)).collect(),
            _ => BTreeSet::new(),
        }
    }

    /// The first value of a mode that lets the owner alone read or write.
    fn private_mode(&self, mode: &Expr) -> Option<u32> {
        self.values(mode).into_iter().find(|bits| bits & 0o600 != 0 && bits & OTHERS == 0)
    }

    /// Whether a comparison of `masked` with `expected` asks for the access of the group and others to a file: with their
    /// bits of its mode alone, as in `meta.mode() & 0o077 == 0`, or whether more bits are those of a mode that gives them
    /// none, as in `meta.mode() & 0o777 == 0o600`. The order of such modes, as in `meta.mode() & 0o7777 >= 0o4000` and in
    /// `meta.mode() & 0o4077 >= 0o4000`, goes by the higher bits, except that `meta.mode() & 0o777 <= 0` is
    /// `meta.mode() & 0o777 == 0`, and that `meta.mode() & 0o4077 > 0o4000` needs one of the lower bits too. In
    /// `meta.mode() & 0o10077 > 0o4000` they decide nothing, since no mode has the bit of the limit there. `first`:
    /// `masked` is the left side of `op`.
    fn asks_for_access_of_others(&self, masked: &Expr, op: &BinOp, expected: &Expr, first: bool) -> bool {
        let Expr::Binary(syn::ExprBinary { left, op: BinOp::BitAnd(_), right, .. }) = peel(masked) else { return false };
        let limit = self.bits(expected);
        // Every value that the source gives for it counts, since a constant can have another one in another module.
        let every = |holds: fn(u32) -> bool| !limit.is_empty() && limit.iter().all(|bits| holds(*bits));
        let is_exact = every(|bits| bits == 0) || matches!(op, BinOp::Eq(_) | BinOp::Ne(_));
        // The order splits the modes after the limit, or before it: `> 0o4000` and `<= 0o4000` after 0o4000, and `>= 0o4000`
        // and `< 0o4000` after 0o3777.
        let past = if first { matches!(op, BinOp::Gt(_) | BinOp::Le(_)) } else { matches!(op, BinOp::Lt(_) | BinOp::Ge(_)) };
        // Whether two modes that differ in the bits of others alone can be on two sides of that place. Both have its higher
        // bits then, as far as the mask leaves them.
        let splits_others = |mask: u32, bits: u32| {
            let last = if past { Some(bits) } else { bits.checked_sub(1) };
            last.is_some_and(|last| last & !PERMISSIONS & !mask == 0 && last & PERMISSIONS < OTHERS)
        };
        let goes_by_others = |mask: u32| is_exact || limit.is_empty() || limit.iter().any(|bits| splits_others(mask, *bits));
        let gives_none = is_exact && limit.iter().any(|bits| bits & OTHERS == 0);
        let has_their_bits = |mask: &Expr| {
            let of_others = |bits: &u32| {
                let alone = bits & PERMISSIONS == OTHERS && (*bits <= PERMISSIONS || goes_by_others(*bits));
                alone || bits & OTHERS == OTHERS && gives_none
            };
            self.bits(mask).iter().any(of_others)
        };
        [(left, right), (right, left)].into_iter().any(|(mode, mask)| reads_mode(mode) && has_their_bits(mask))
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_item(&mut self, item: &'ast Item) {
        if for_tests(item_attrs(item)) {
            return;
        }
        let declared = match item {
            Item::Enum(item) => Some(&item.ident),
            Item::Mod(item) => Some(&item.ident),
            Item::Struct(item) => Some(&item.ident),
            Item::Trait(item) => Some(&item.ident),
            Item::Union(item) => Some(&item.ident),
            // `type Result<T> = std::result::Result<T, Error>` is the same type with fewer arguments, as after an import of it.
            Item::Type(item) => match &*item.ty {
                syn::Type::Path(of) if of.path.segments.last().is_some_and(|of| of.ident == item.ident) => {
                    let path = of.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
                    self.imports.push((path, item.ident.to_string(), of.path.leading_colon.is_some()));
                    None
                }
                _ => Some(&item.ident),
            },
            _ => None,
        };
        if let Some(name) = declared {
            self.declares(&name.to_string());
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !for_tests(&f.attrs) {
            self.has_method(&f.sig);
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if !for_tests(&f.attrs) {
            self.has_method(&f.sig);
            visit::visit_trait_item_fn(self, f);
        }
    }

    /// `fn f<Option: Keep>(..)` gives the name another type.
    fn visit_type_param(&mut self, parameter: &'ast syn::TypeParam) {
        self.declares(&parameter.ident.to_string());
        visit::visit_type_param(self, parameter);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let absolute = item.leading_colon.is_some();
        self.imports.extend(imported(&item.tree, &[]).into_iter().map(|(path, local)| (path, local, absolute)));
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        let name = m.ident.to_string();
        if MODULES.contains(&name.as_str()) {
            self.modules.insert(name);
        }
        visit::visit_item_mod(self, m);
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        if !for_tests(expr_attrs(e)) {
            visit::visit_expr(self, e);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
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
            let Expr::Path(path) = peel(&call.func) else { return false };
            let mut segments = path.path.segments.iter().rev();
            segments.next().is_some_and(|name| name.ident == "mode")
                && segments.next().is_some_and(|owner| owner.ident == "PermissionsExt" || owner.ident == "MetadataExt")
        }
        Expr::Cast(cast) => reads_mode(&cast.expr),
        _ => false,
    }
}

/// What a `use` tree after the path `before` imports: the whole path of each name, `*` last for a glob, and the name it
/// gets in the file. `self` in braces stands for the module before it.
pub(super) fn imported(tree: &syn::UseTree, before: &[String]) -> Vec<(Vec<String>, String)> {
    let path_to = |name: &str| [before, &[name.to_owned()]].concat();
    match tree {
        syn::UseTree::Path(p) => imported(&p.tree, &path_to(&p.ident.to_string())),
        syn::UseTree::Group(group) => group.items.iter().flat_map(|tree| imported(tree, before)).collect(),
        syn::UseTree::Name(name) if name.ident == "self" => before.last().map(|module| (before.to_vec(), module.clone())).into_iter().collect(),
        syn::UseTree::Name(name) => vec![(path_to(&name.ident.to_string()), name.ident.to_string())],
        syn::UseTree::Rename(name) if name.ident == "self" => vec![(before.to_vec(), name.rename.to_string())],
        syn::UseTree::Rename(name) => vec![(path_to(&name.ident.to_string()), name.rename.to_string())],
        syn::UseTree::Glob(_) => vec![(path_to("*"), "*".to_owned())],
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
    /// The systems that can compile the current node, as far as the `cfg` attributes of the file and of the declarations
    /// of its module tell.
    systems: Systems,
    /// Whether the `impl` around the current node has bounds.
    has_bounds: bool,
    /// The names of the modules, types and functions around the current node.
    scope: Vec<Part>,
    /// How many names of `scope` are those of modules.
    modules: usize,
    /// The bounds of the `impl` around the current node, outside its methods.
    bounds: BTreeSet<String>,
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
        let around = self.systems;
        self.systems = around.under(attrs);
        walk(self);
        self.systems = around;
    }

    /// Whether the system of the walk can compile the current node.
    fn on_system(&self) -> bool {
        self.systems.has(self.system)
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
            // A function in the code of a method is there for every argument.
            let bounds = std::mem::take(&mut calls.bounds);
            calls.functions.push(Function {
                at: calls.functions.len(),
                path: calls.scope.clone(),
                modules: calls.modules,
                receiver: None,
                has_bounds: calls.has_bounds,
                bounds: bounds.clone(),
                on_system: calls.on_system(),
                file_only,
                places: Vec::new(),
                guards: Guards::default(),
                calls: HashSet::new(),
                passed: HashSet::new(),
                references: HashSet::new(),
                locals: HashMap::new(),
            });
            walk(calls);
            calls.bounds = bounds;
            calls.current = around;
        });
    }

    fn function(&mut self, sig: &Signature, block: &syn::Block, file_only: bool) {
        self.code_of(&sig.ident, file_only, |walk| {
            if let Some(function) = walk.current() {
                function.receiver = sig.receiver().map(|receiver| receiver.to_token_stream().to_string());
            }
            for input in &sig.inputs {
                if let syn::FnArg::Typed(input) = input {
                    walk.under(&input.attrs, |walk| walk.binds(&input.pat, builder_in(&input.ty)));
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
        if self.system == System::MacOs && !self.on_system() {
            return;
        }
        let builder = builder.filter(|_| bound_name(pat).is_some());
        let mut names = Bound::default();
        names.visit_pat(pat);
        let (here, here_on_unix) = (self.on_system(), self.systems.has(System::Unix));
        let Some(function) = self.current() else { return };
        for name in names.0 {
            // A name that a `cfg` hides on one system leaves the one before it there.
            let before = function.locals.get(&name).copied();
            let on_system = here || before.is_some_and(|before| before.on_system);
            let builder = if here_on_unix { builder } else { before.and_then(|before| before.builder) };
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
    /// `cfg` around the node or the module, the whole crate is for Unix systems that it does not name.
    fn has_modes(&self) -> bool {
        !self.systems.has(System::Windows) && (self.system == System::Windows || self.on_system())
    }

    fn calls(&mut self, call: Call) {
        if self.on_system()
            && let Some(function) = self.current()
        {
            function.calls.insert(call);
        }
    }

    /// Reads a path. `used` gives the set of the function that the path goes to, `None` for one that is called there.
    fn uses_path(&mut self, path: &syn::Path, used: Option<fn(&mut Function) -> &mut HashSet<Call>>) {
        if !self.on_system() || self.is_local(path) {
            return;
        }
        let guards = self.names.guards(path, self.system);
        if let Some(function) = self.current() {
            if let Some(guards) = guards {
                function.guards = function.guards.or(guards);
            }
            if let Some(used) = used {
                used(function).insert(Call::of(path));
            }
        }
    }

    /// Reads the arguments of `name`, one of [`CALLS_AT_ONCE`], without the value that it is called on.
    fn passes_to(&mut self, name: &syn::Ident, args: &[&Expr]) {
        for (at, arg) in args.iter().enumerate() {
            match peel(arg) {
                Expr::Path(function) if at + 1 == args.len() || name == "map_or_else" => {
                    self.under(&function.attrs, |walk| walk.uses_path(&function.path, Some(|function| &mut function.passed)));
                }
                _ => self.visit_expr(arg),
            }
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
        let has_bounds = i.generics.where_clause.is_some() || i.generics.type_params().any(|param| !param.bounds.is_empty());
        let (part, bounds) = Part::of_impl(i);
        let around = (std::mem::replace(&mut self.has_bounds, has_bounds), std::mem::replace(&mut self.bounds, bounds));
        self.within(part, |walk| visit::visit_item_impl(walk, i));
        (self.has_bounds, self.bounds) = around;
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        self.within(Part::of_trait(i), |walk| visit::visit_item_trait(walk, i));
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let file_only = matches!(f.vis, syn::Visibility::Inherited) && !self.names.renamed.contains(&f.sig.ident.to_string());
        self.function(&f.sig, &f.block, file_only);
    }

    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        self.code_of(&i.ident, false, |walk| walk.visit_expr(&i.expr));
    }

    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        self.code_of(&i.ident, false, |walk| walk.visit_expr(&i.expr));
    }

    fn visit_impl_item_const(&mut self, i: &'ast syn::ImplItemConst) {
        self.under(&i.attrs, |walk| walk.code_of(&i.ident, false, |walk| walk.visit_expr(&i.expr)));
    }

    fn visit_trait_item_const(&mut self, i: &'ast syn::TraitItemConst) {
        if let Some((_, value)) = &i.default {
            self.under(&i.attrs, |walk| walk.code_of(&i.ident, false, |walk| walk.visit_expr(value)));
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.under(&f.attrs, |walk| walk.function(&f.sig, &f.block, false));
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
        if self.names.is_called_at_once(&e.method) {
            self.visit_expr(&e.receiver);
            self.passes_to(&e.method, &e.args.iter().collect::<Vec<_>>());
        } else {
            visit::visit_expr_method_call(self, e);
        }
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        // `(open)(path)` and `(&open)(path)` call `open` too.
        if let Expr::Path(function) = peel(&e.func) {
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
            self.under(&function.attrs, |walk| walk.uses_path(&function.path, None));
            let args: Vec<&Expr> = e.args.iter().collect();
            if let (Some(name), [on, args @ ..]) = (self.names.calls_at_once(&function.path), args.as_slice()) {
                self.visit_expr(on);
                self.passes_to(name, args);
            } else {
                for arg in args {
                    self.visit_expr(arg);
                }
            }
        } else {
            visit::visit_expr_call(self, e);
        }
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        if self.system == System::MacOs
            && self.has_modes()
            && matches!(e.op, BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Gt(_) | BinOp::Ge(_) | BinOp::Lt(_) | BinOp::Le(_))
            && [(&e.left, &e.right, true), (&e.right, &e.left, false)]
                .into_iter()
                .any(|(one, other, first)| self.names.asks_for_access_of_others(one, &e.op, other, first))
            && let Some(function) = self.current()
        {
            function.places.push(Place { what: What::Existing, span: e.span() });
        }
        visit::visit_expr_binary(self, e);
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        self.uses_path(&e.path, Some(|function| &mut function.references));
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // These make text or tokens of their arguments.
        if mac.path.segments.last().is_some_and(|name| is_quoting(&name.ident)) {
            return;
        }
        for arg in macro_args(mac) {
            Walk::visit_expr(self, &arg);
        }
    }
}
