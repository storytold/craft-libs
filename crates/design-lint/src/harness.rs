//! `test/harness`: a `#[test]` that never runs, because every target that compiles its file has `harness = false`.
//!
//! The standard harness collects the `#[test]` functions of a target. A target without it runs only what its own `main`
//! runs, such as the `#[trial]` functions of `craft_ui::testing::run`, and the compiler says nothing about the others.
//! The rule reads the targets from the manifests and follows their module declarations, so it covers a library whose
//! test target has no harness, and files outside its folder that `#[path]` pulls in.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, ItemFn, Macro, Meta, Token};

use crate::report::Finding;
use crate::time_bounds::{FileModules, Targets, is_default_target, normalize};

/// Rule id of a `#[test]` that no standard test harness runs.
pub const HARNESS: &str = "test/harness";

/// The tables of a manifest that name targets, the folder of the targets without a path, and whether `cargo test` runs
/// such a target when its `test` key does not say.
const KINDS: [(&str, &str, bool); 5] =
    [("lib", "src", true), ("bin", "src/bin", true), ("test", "tests", true), ("bench", "benches", false), ("example", "examples", false)];

/// Who runs the tests of the targets that start at a file.
#[derive(Clone, Copy, Debug, Default)]
struct Runners {
    /// The standard harness, in a target that `cargo test` runs.
    standard: bool,
    /// The target's own `main`: `harness = false`.
    own: bool,
    /// The manifest names a library or a program, or a test, that starts at the file or has the name of the target that
    /// Cargo would find there. Cargo then finds no other target of that kind there itself.
    ships: bool,
    test: bool,
}

/// What the `Cargo.toml` files say about the harness of each target.
#[derive(Debug, Default)]
pub(crate) struct TestTargets {
    /// The files that the targets named in a manifest start at, and the usual files for their names. A target without a path
    /// can start at each of its usual files.
    named: HashMap<PathBuf, Runners>,
    /// The folders of the packages whose `tests` folder Cargo looks through: `autotests` is not off.
    finds_tests: HashSet<PathBuf>,
}

impl TestTargets {
    /// Adds the targets of the manifest in `folder`.
    pub(crate) fn read(&mut self, folder: &Path, manifest: &toml::Table) {
        let text = |table: &toml::Value, key: &str| table.get(key).and_then(toml::Value::as_str).map(str::to_owned);
        let flag = |table: &toml::Value, key: &str| table.get(key).and_then(toml::Value::as_bool);
        let package = manifest.get("package");
        if package.is_some_and(|package| flag(package, "autotests") != Some(false)) {
            self.finds_tests.insert(folder.to_owned());
        }
        let package_name = package.and_then(|package| text(package, "name"));
        for (kind, sources, tested) in KINDS {
            let entries = manifest.get(kind).map_or(&[][..], |entry| entry.as_array().map_or(std::slice::from_ref(entry), Vec::as_slice));
            for target in entries {
                let name = text(target, "name");
                let usual = match &name {
                    _ if kind == "lib" => vec!["src/lib.rs".to_owned()],
                    Some(name) => {
                        let main = (kind == "bin" && package_name.as_ref() == Some(name)).then(|| "src/main.rs".to_owned());
                        [format!("{sources}/{name}.rs"), format!("{sources}/{name}/main.rs")].into_iter().chain(main).collect()
                    }
                    None => Vec::new(),
                };
                let paths = text(target, "path").map_or_else(|| usual.clone(), |path| vec![path]);
                for path in usual.iter().chain(&paths) {
                    let runners = self.named.entry(normalize(&folder.join(path))).or_default();
                    runners.ships |= matches!(kind, "lib" | "bin");
                    runners.test |= kind == "test";
                }
                let standard = flag(target, "harness") != Some(false);
                for path in &paths {
                    let runners = self.named.entry(normalize(&folder.join(path))).or_default();
                    runners.standard |= standard && flag(target, "test").unwrap_or(tested);
                    runners.own |= !standard;
                }
            }
        }
    }

    /// Whether Cargo takes the file at `path` as a test target without an entry in the manifest.
    fn is_found_test(&self, path: &Path) -> bool {
        let folder = path.parent();
        let tests = folder.filter(|folder| folder.ends_with("tests") || !path.ends_with("main.rs")).or_else(|| folder.and_then(Path::parent));
        tests.filter(|tests| tests.ends_with("tests")).and_then(Path::parent).is_some_and(|package| self.finds_tests.contains(package))
    }
}

/// Which of `files` are compiled into a target with `harness = false` and into none that the standard harness runs.
pub(crate) fn unharnessed(files: &[&FileModules], targets: &Targets) -> Vec<bool> {
    let index: HashMap<&Path, usize> = files.iter().enumerate().map(|(i, file)| (file.relative.as_path(), i)).collect();
    let starts = files.iter().map(|file| {
        let path = &file.relative;
        let mut runners = targets.tests.named.get(path).copied().unwrap_or_default();
        // A target that Cargo finds itself has the standard harness, also when the manifest names its file as another one.
        // A `src/lib.rs` in a folder without a package is a module like any other.
        let package = path.ancestors().find(|folder| folder.ends_with("src")).and_then(Path::parent);
        let ships = package.is_some_and(|package| targets.packages.contains_key(package)) && is_default_target(path, targets);
        runners.standard |= !runners.ships && ships || !runners.test && targets.tests.is_found_test(path);
        runners
    });
    let starts: Vec<Runners> = starts.collect();
    let reached = |starts_here: fn(&Runners) -> bool| {
        // A file loaded by `#[path]`, as the root of a target is, looks for its modules in another folder than one
        // loaded by a plain declaration.
        let mut visited = vec![[false; 2]; files.len()];
        let mut pending: Vec<(usize, bool)> = (0..files.len()).filter(|&i| starts_here(&starts[i])).map(|i| (i, true)).collect();
        while let Some((i, path_override)) = pending.pop() {
            let layout = usize::from(path_override);
            if std::mem::replace(&mut visited[i][layout], true) {
                continue;
            }
            for decl in &files[i].declared[layout] {
                let children = decl.candidates.iter().filter_map(|candidate| index.get(candidate.as_path()));
                pending.extend(children.map(|&child| (child, decl.path_override)));
            }
        }
        visited
    };
    let (own, standard) = (reached(|runners| runners.own), reached(|runners| runners.standard));
    own.into_iter().zip(standard).map(|(own, standard)| own.contains(&true) && !standard.contains(&true)).collect()
}

/// The findings of a file that [`unharnessed`] names, also in the macros it calls or defines.
pub(crate) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut tests = Tests { findings: Vec::new() };
    tests.visit_file(tree);
    tests.findings
}

struct Tests {
    findings: Vec<Finding>,
}

impl Tests {
    fn flag(&mut self, name: &Ident) {
        let (start, end) = (name.span().start(), name.span().end());
        let message = format!(
            "`#[test]` fn `{name}` never runs: only targets with `harness = false` compile this file; mark it `#[trial]` \
             (`craft_ui::testing::trial`), or call it from the target's own `main`"
        );
        self.findings.push(Finding::new(HARNESS, start.line, start.column + 1, end.line, message));
    }

    /// Reads the tokens of a macro, which can be a pattern such as `#[test] fn $name() {}`.
    fn tokens(&mut self, tokens: TokenStream) {
        // `test`: an attribute before the next `fn` makes it a test. `named`: the next identifier is the name of a test.
        let (mut after_hash, mut test, mut named) = (false, false, false);
        for token in tokens {
            let hash = std::mem::replace(&mut after_hash, matches!(&token, TokenTree::Punct(p) if p.as_char() == '#'));
            match &token {
                TokenTree::Group(group) if hash && group.delimiter() == Delimiter::Bracket => {
                    test |= syn::parse2::<Meta>(group.stream()).is_ok_and(|meta| is_test(&meta));
                }
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(word) if *word == "fn" => named = std::mem::take(&mut test),
                TokenTree::Ident(name) if std::mem::take(&mut named) => self.flag(name),
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Tests {
    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if f.attrs.iter().any(|attr: &Attribute| is_test(&attr.meta)) {
            self.flag(&f.sig.ident);
        }
        visit::visit_item_fn(self, f);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // These make text or tokens of what they get, not a test.
        if mac.path.segments.last().is_some_and(|name| ["stringify", "quote", "quote_spanned"].iter().any(|quotes| name.ident == quotes)) {
            return;
        }
        if !mac.path.is_ident("macro_rules") {
            self.tokens(mac.tokens.clone());
            return;
        }
        // Only what an arm expands to, after its `=>`, writes a test. The pattern before it names what the macro takes.
        let mut expands = false;
        for token in mac.tokens.clone() {
            match token {
                TokenTree::Punct(p) => expands = p.as_char() == '>',
                TokenTree::Group(group) if std::mem::take(&mut expands) => self.tokens(group.stream()),
                _ => {}
            }
        }
    }
}

/// Whether an attribute hands its function to the standard harness: `#[test]`, `#[tokio::test]`, `#[rstest]`,
/// `#[test_case(..)]`, or a `cfg_attr` with one of them. `#[wasm_bindgen_test]` has a runner of its own.
fn is_test(meta: &Meta) -> bool {
    if let Meta::List(list) = meta
        && list.path.is_ident("cfg_attr")
    {
        let metas = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated);
        return metas.is_ok_and(|metas| metas.iter().skip(1).any(is_test));
    }
    meta.path().segments.last().is_some_and(|segment| ["test", "rstest", "test_case"].iter().any(|name| segment.ident == name))
}
