//! `test/feature-off`: a test that needs a feature off, in a crate whose test builds always turn the feature on.
//!
//! A crate can name itself in its `[dev-dependencies]` to give its tests a feature, as in
//! `craft-zip = { path = ".", features = ["lenient-zstd"] }`. Cargo then builds every test of the crate with that feature,
//! also with `--no-default-features`. A test under `#[cfg(not(feature = "lenient-zstd"))]` is compiled nowhere, and
//! nothing says so.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Item, ItemFn, Lit, Meta, Token};

use super::{FEATURE_OFF, is_test_fn};
use crate::report::Finding;
use crate::rules::is_test_attr;
use crate::time_bounds::{FunctionLines, function_lines, is_test_harness, item_attrs, normalize};

/// The features that the tests of each package always have, by the folder of its manifest.
pub(crate) type TestFeatures = BTreeMap<PathBuf, BTreeSet<String>>;

/// The features that the package of the manifest in `folder` turns on for its own tests: those of its dev-dependency on
/// itself, with the features that they turn on. Another version of the package, or a package of its name in another folder,
/// is a crate of its own. `workspace` is the manifest at the root, for a dependency with `workspace = true`.
pub(crate) fn own_features(folder: &Path, manifest: &toml::Table, workspace: Option<&toml::Table>) -> BTreeSet<String> {
    let mut on = BTreeSet::new();
    let text = |value: &toml::Value| value.as_str().map(str::to_owned);
    let Some(package) = manifest.get("package").and_then(|package| package.get("name")).and_then(text) else { return on };
    let shared = workspace.and_then(|root| root.get("workspace")).and_then(|workspace| workspace.get("dependencies"));
    let flag = |dependency: &toml::Value, name: &str| dependency.get(name).and_then(toml::Value::as_bool);
    let mut pending: Vec<String> = Vec::new();
    for (key, dependency) in manifest.get("dev-dependencies").and_then(toml::Value::as_table).into_iter().flatten() {
        // The path of an entry of the workspace starts at the root.
        let inherited = flag(dependency, "workspace") == Some(true);
        let (source, base) = if inherited { (shared.and_then(|shared| shared.get(key)), Path::new("")) } else { (Some(dependency), folder) };
        let Some(source) = source else { continue };
        let here = source.get("path").and_then(toml::Value::as_str).is_some_and(|path| normalize(&base.join(path)) == normalize(folder));
        if !here || source.get("package").and_then(text).as_ref().unwrap_or(key) != &package {
            continue;
        }
        for entry in [source, dependency] {
            pending.extend(entry.get("features").and_then(toml::Value::as_array).into_iter().flatten().filter_map(text));
        }
        // Cargo reads the member's own value only when it turns the default features on.
        if flag(source, "default-features") != Some(false) || flag(dependency, "default-features") == Some(true) {
            pending.push("default".to_owned());
        }
    }
    let table = manifest.get("features").and_then(toml::Value::as_table);
    while let Some(feature) = pending.pop() {
        if let Some(others) = table.and_then(|table| table.get(&feature)).and_then(toml::Value::as_array) {
            // `dep:zip` and `zip/deflate` are no features of this package.
            pending.extend(others.iter().filter_map(text).filter(|other| !other.contains([':', '/']) && !on.contains(other)));
        }
        on.insert(feature);
    }
    on
}

/// A condition of a `cfg` attribute.
#[derive(Clone)]
enum Condition {
    Feature(String),
    /// `test`.
    Test,
    /// A setting that this rule does not judge.
    Other,
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Vec<Condition>),
}

impl Condition {
    fn of(meta: &Meta) -> Self {
        match meta {
            Meta::Path(name) if name.is_ident("test") => Self::Test,
            Meta::NameValue(pair) if pair.path.is_ident("feature") => match &pair.value {
                Expr::Lit(syn::ExprLit { lit: Lit::Str(name), .. }) => Self::Feature(name.value()),
                _ => Self::Other,
            },
            Meta::List(list) => {
                let build = ["all", "any", "not"].into_iter().zip([Self::All, Self::Any, Self::Not]).find(|(name, _)| list.path.is_ident(name));
                let parts = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated);
                match (build, parts) {
                    (Some((_, build)), Ok(parts)) => build(parts.iter().map(Self::of).collect()),
                    _ => Self::Other,
                }
            }
            _ => Self::Other,
        }
    }

    /// Its value when the features `on` are on and nothing is known about the others and the rest of the build. `tested`:
    /// the build sets `test`.
    fn value(&self, on: &BTreeSet<String>, tested: bool) -> Option<bool> {
        let settled = |parts: &[Self], by: bool| {
            let values: Vec<Option<bool>> = parts.iter().map(|part| part.value(on, tested)).collect();
            if values.contains(&Some(by)) { Some(by) } else { (!values.contains(&None)).then_some(!by) }
        };
        match self {
            Self::Feature(name) => on.contains(name).then_some(true),
            Self::Test => tested.then_some(true),
            Self::Other => None,
            Self::All(parts) => settled(parts, false),
            Self::Any(parts) => settled(parts, true),
            Self::Not(parts) => settled(parts, false).map(|holds| !holds),
        }
    }

    /// Adds the features it names to `names`.
    fn features(&self, names: &mut BTreeSet<String>) {
        match self {
            Self::Feature(name) => _ = names.insert(name.clone()),
            Self::Test | Self::Other => {}
            Self::All(parts) | Self::Any(parts) | Self::Not(parts) => parts.iter().for_each(|part| part.features(names)),
        }
    }
}

/// A test under `cfg` attributes that name a feature.
pub(super) struct Gated {
    name: String,
    /// A `#[trial]` that no `cfg(test)` is around: the tests of a crate that uses the library can run it, in a build with
    /// other features. Every build of another test has `test`: a `cfg(test)` is around it, or the standard harness runs it.
    shared: bool,
    /// Whether the product compiles its file, which can be the library's in a folder other than `src`.
    ships: bool,
    /// The first and the last line of its name, and the column where it starts.
    place: (usize, usize, usize),
    conditions: Vec<Condition>,
    lines: FunctionLines,
}

/// The tests of a file under a `cfg` that names a feature. The `cfg` of a module declaration in another file is not read.
/// `ships`: the product compiles the file.
pub(super) fn gated(tree: &syn::File, ships: bool) -> Vec<Gated> {
    let mut tests = Tests { conditions: conditions(&tree.attrs), under_test: tree.attrs.iter().any(is_test_attr), ships, found: Vec::new() };
    tests.visit_file(tree);
    tests.found
}

/// The findings of a file at `path` with the tests `gated`, and the lines of the tests that have one.
pub(super) fn check(path: &Path, gated: Vec<Gated>, features: &TestFeatures) -> (Vec<Finding>, Vec<FunctionLines>) {
    let package = path.ancestors().skip(1).find_map(|folder| Some((folder, features.get(folder)?)));
    let Some((folder, on)) = package else { return (Vec::new(), Vec::new()) };
    let library = path.starts_with(folder.join("src"));
    let nothing = BTreeSet::new();
    let mut found = (Vec::new(), Vec::new());
    for test in gated.into_iter().filter(|test| !(test.shared && (library || test.ships))) {
        // A condition that holds nowhere anyway is not about the features.
        let off = |c: &&Condition| c.value(on, !test.shared) == Some(false) && c.value(&nothing, !test.shared) != Some(false);
        let Some(condition) = test.conditions.iter().find(off) else { continue };
        let mut names = BTreeSet::new();
        condition.features(&mut names);
        let names: Vec<String> = names.intersection(on).map(|name| format!("`{name}`")).collect();
        let (line, end_line, column) = test.place;
        let message = format!(
            "test `{}` never runs: the crate's dev-dependency on itself turns on {} in every test build, and the test's `cfg` needs it off; \
             check something that every build does, or take the feature out of the `[dev-dependencies]` entry and run the crate's tests \
             without it in CI",
            test.name,
            names.join(", ")
        );
        found.0.push(Finding::new(FEATURE_OFF, line, column, end_line, message));
        found.1.push(test.lines);
    }
    found
}

struct Tests {
    /// The conditions around the current item.
    conditions: Vec<Condition>,
    /// Whether a `cfg(test)` is around the current item.
    under_test: bool,
    ships: bool,
    found: Vec<Gated>,
}

fn conditions(attrs: &[Attribute]) -> Vec<Condition> {
    let parsed = attrs.iter().filter(|attr| attr.path().is_ident("cfg")).filter_map(|attr| attr.parse_args::<Meta>().ok());
    parsed.map(|meta| Condition::of(&meta)).collect()
}

impl<'ast> Visit<'ast> for Tests {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = (self.conditions.len(), self.under_test);
        self.conditions.extend(conditions(item_attrs(item)));
        self.under_test |= item_attrs(item).iter().any(is_test_attr);
        visit::visit_item(self, item);
        self.conditions.truncate(outer.0);
        self.under_test = outer.1;
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        let mut names = BTreeSet::new();
        self.conditions.iter().for_each(|condition| condition.features(&mut names));
        if is_test_fn(&f.attrs) && !names.is_empty() {
            let (start, end) = (f.sig.ident.span().start(), f.sig.ident.span().end());
            self.found.push(Gated {
                name: f.sig.ident.to_string(),
                shared: !self.under_test && !f.attrs.iter().any(is_test_harness),
                ships: self.ships,
                place: (start.line, end.line, start.column + 1),
                conditions: self.conditions.clone(),
                lines: function_lines(&f.attrs, &f.vis, &f.sig, f.span()),
            });
        }
        visit::visit_item_fn(self, f);
    }
}
