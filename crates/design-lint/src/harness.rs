//! `test/harness`: a `#[test]` or a `#[trial]` that never runs, because of the targets that compile its file.
//!
//! The standard harness collects the `#[test]` functions of a target. A target without it (`harness = false`) runs only
//! what its own `main` runs, such as the `#[trial]` functions of `craft_ui::testing::run`, and the compiler says nothing
//! about the others. `cargo test` also skips whole targets: those with `test = false`, and examples and benchmarks
//! without `test = true`. The rule reads the targets from the manifests and follows their module declarations, so it
//! covers a library whose test target has no harness, and files outside its folder that `#[path]` pulls in.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Item, ItemFn, Macro, Meta, Token, parse_quote};

use crate::report::Finding;
use crate::rules::is_test_attr;
use crate::time_bounds::{FileModules, FunctionLines, Purpose, Targets, function_lines, is_default_target, item_attrs, normalize};

/// Rule id of a `#[test]` or a `#[trial]` that `cargo test` never runs.
pub const HARNESS: &str = "test/harness";

/// The tables of a manifest that name targets, the folder of the targets without a path, and whether `cargo test` runs
/// such a target when its `test` key does not say.
const KINDS: [(&str, &str, bool); 5] =
    [("lib", "src", true), ("bin", "src/bin", true), ("test", "tests", true), ("bench", "benches", false), ("example", "examples", false)];

/// The folders where Cargo finds targets without an entry in the manifest, and the `package` keys that turn this off.
/// [`is_default_target`] covers the library and the programs.
const FOUND: [(&str, &str); 3] = [("tests", "autotests"), ("benches", "autobenches"), ("examples", "autoexamples")];

/// Why tests of a file never run.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Gap {
    /// The standard harness runs them, or no target compiles the file.
    #[default]
    None,
    /// Of the targets that `cargo test` runs, only those with `harness = false` compile the file. They run its trials.
    Harness,
    /// `cargo test` skips every target that compiles the file, and one of them is a library. The crates that use the
    /// library can run its trials, but not those under `#[cfg(test)]`, which is off there. `all_trials`: the library
    /// declares the whole file under `#[cfg(test)]`.
    Library { all_trials: bool },
    /// `cargo test` skips every target that compiles the file, and none of them is a library.
    Program,
}

/// Who runs the tests of the targets that start at a file.
#[derive(Clone, Copy, Debug, Default)]
struct Runners {
    /// The standard harness, in a target that `cargo test` runs.
    standard: bool,
    /// The own `main` of a target that `cargo test` runs: `harness = false`.
    own: bool,
    /// Nobody, for a library that `cargo test` skips.
    skipped_library: bool,
    /// Nobody, for another target that `cargo test` skips.
    skipped_program: bool,
}

/// What the `Cargo.toml` files say about the harness of each target.
#[derive(Debug, Default)]
pub(crate) struct TestTargets {
    /// The files that the targets named in a manifest start at. A target without a path can start at each of the usual
    /// files for its name.
    named: HashMap<PathBuf, Runners>,
    /// The same files and the usual files for the names of targets with a path, each with the folder of the kind in
    /// [`KINDS`] and the folder of the package that names it. Cargo finds no other target of that kind there itself for
    /// that package, but it still does for another package.
    taken: HashMap<PathBuf, Vec<(&'static str, PathBuf)>>,
    /// The folders of [`FOUND`] that Cargo looks through.
    searched: HashSet<PathBuf>,
}

impl TestTargets {
    /// Adds the targets of the manifest in `folder`.
    pub(crate) fn read(&mut self, folder: &Path, manifest: &toml::Table) {
        let text = |table: &toml::Value, key: &str| table.get(key).and_then(toml::Value::as_str).map(str::to_owned);
        let flag = |table: &toml::Value, key: &str| table.get(key).and_then(toml::Value::as_bool);
        let package = manifest.get("package");
        if let Some(package) = package {
            let searched = FOUND.into_iter().filter(|(_, key)| flag(package, key) != Some(false));
            self.searched.extend(searched.map(|(sources, _)| normalize(&folder.join(sources))));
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
                    self.taken.entry(normalize(&folder.join(path))).or_default().push((sources, normalize(folder)));
                }
                let standard = flag(target, "harness") != Some(false);
                let tested = flag(target, "test").unwrap_or(tested);
                for path in &paths {
                    let runners = self.named.entry(normalize(&folder.join(path))).or_default();
                    runners.standard |= tested && standard;
                    runners.own |= tested && !standard;
                    runners.skipped_library |= !tested && kind == "lib";
                    runners.skipped_program |= !tested && kind != "lib";
                }
            }
        }
    }

    /// Whether the manifest in `package` names a target of the kind whose folder in [`KINDS`] is `sources`, and the target
    /// starts at the file at `path` or has the name of the one that Cargo would find there.
    fn takes(&self, package: &Path, sources: &str, path: &Path) -> bool {
        self.taken.get(path).is_some_and(|by| by.iter().any(|(kind, folder)| *kind == sources && folder == package))
    }

    /// Whether a target that a manifest names, or one of a folder of [`FOUND`], starts at the file at `path`.
    pub(crate) fn starts_at(&self, path: &Path) -> bool {
        self.named.contains_key(path) || self.found(path).contains(&true)
    }

    /// Whether Cargo takes the file at `path` as a target of each folder of [`FOUND`] without an entry in the manifest.
    fn found(&self, path: &Path) -> [bool; FOUND.len()] {
        // Cargo leaves out the files whose name starts with a dot.
        if path.file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b".")) {
            return [false; FOUND.len()];
        }
        let parent = path.parent();
        // `examples/examples/main.rs` is the example `examples`, so the name of the parent folder alone does not tell.
        let above = parent.filter(|_| path.ends_with("main.rs")).and_then(Path::parent);
        std::array::from_fn(|kind| {
            let (sources, _) = FOUND[kind];
            let is_searched = |folder: &&Path| folder.ends_with(sources) && self.searched.contains(*folder);
            let searched = parent.filter(is_searched).or_else(|| above.filter(is_searched));
            searched.and_then(Path::parent).is_some_and(|package| !self.takes(package, sources, path))
        })
    }
}

/// Why tests of each of `files` never run.
pub(crate) fn gaps(files: &[&FileModules], targets: &Targets) -> Vec<Gap> {
    let index: HashMap<&Path, usize> = files.iter().enumerate().map(|(i, file)| (file.relative.as_path(), i)).collect();
    let starts = files.iter().map(|file| {
        let path = &file.relative;
        let mut runners = targets.tests.named.get(path).copied().unwrap_or_default();
        // A target that Cargo finds itself has the standard harness, also when the manifest names its file as another one.
        // A `src/lib.rs` in a folder without a package is a module like any other.
        let package = path.ancestors().find(|folder| folder.ends_with("src")).and_then(Path::parent);
        let sources = if path.ends_with("src/lib.rs") { "src" } else { "src/bin" };
        let finds = |package: &Path| targets.packages.contains_key(package) && !targets.tests.takes(package, sources, path);
        let ships = package.is_some_and(finds) && is_default_target(path, targets);
        let [test, bench, example] = targets.tests.found(path);
        runners.standard |= ships || test;
        runners.skipped_program |= bench || example;
        runners
    });
    let starts: Vec<Runners> = starts.collect();
    // Whether the targets that `starts_here` picks compile each file: `[without cfg(test), under cfg(test)]`.
    let reached = |starts_here: fn(&Runners) -> bool| {
        // A file loaded by `#[path]`, as the root of a target is, looks for its modules in another folder than one
        // loaded by a plain declaration.
        let mut visited = vec![[[false; 2]; 2]; files.len()];
        let mut pending: Vec<(usize, bool, bool)> = (0..files.len()).filter(|&i| starts_here(&starts[i])).map(|i| (i, true, false)).collect();
        while let Some((i, path_override, under_test)) = pending.pop() {
            let layout = usize::from(path_override);
            let under_test = under_test || files[i].purpose == Purpose::Test;
            if std::mem::replace(&mut visited[i][layout][usize::from(under_test)], true) {
                continue;
            }
            for decl in &files[i].declared[layout] {
                let children = decl.candidates.iter().filter_map(|candidate| index.get(candidate.as_path()));
                pending.extend(children.map(|&child| (child, decl.path_override, under_test || decl.purpose == Purpose::Test)));
            }
        }
        let ways = visited.into_iter().map(|[plain, by_path]| [plain[0] || by_path[0], plain[1] || by_path[1]]);
        ways.collect::<Vec<_>>()
    };
    let (standard, own) = (reached(|runners| runners.standard), reached(|runners| runners.own));
    let (library, program) = (reached(|runners| runners.skipped_library), reached(|runners| runners.skipped_program));
    let gap = |i: usize| match [&standard, &own, &library, &program].map(|reached| reached[i].contains(&true)) {
        [true, ..] | [false, false, false, false] => Gap::None,
        [_, true, ..] => Gap::Harness,
        [_, _, true, _] => Gap::Library { all_trials: !library[i][0] },
        [.., true] => Gap::Program,
    };
    (0..files.len()).map(gap).collect()
}

/// The findings of a file with the gap `gap`, also in the macros it calls or defines, and the lines of the functions with
/// a finding outside macros.
pub(crate) fn check(tree: &syn::File, gap: Gap) -> (Vec<Finding>, Vec<FunctionLines>) {
    let mut tests = Tests { gap, under_test: false, in_macro: false, findings: Vec::new(), functions: Vec::new() };
    if gap != Gap::None {
        tests.visit_file(tree);
    }
    (tests.findings, tests.functions)
}

/// What an attribute makes of its function.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    /// `#[test]` or another attribute for the standard harness.
    Test,
    /// `#[trial]`, which a target's own `main` runs.
    Trial,
}

struct Tests {
    gap: Gap,
    /// Whether an item around the visited one has a `#[cfg(test)]`.
    under_test: bool,
    /// Whether the function is in the tokens of a macro, where `craft_ui::registry!` finds no trial.
    in_macro: bool,
    findings: Vec<Finding>,
    functions: Vec<FunctionLines>,
}

impl Tests {
    /// Reports the function `name` of the kind `kind` when it never runs.
    fn flag(&mut self, kind: Kind, name: &Ident) {
        let mut message = match (kind, self.gap) {
            (_, Gap::None) | (Kind::Trial, Gap::Harness) => return,
            (Kind::Trial, Gap::Library { all_trials }) if !all_trials && !self.under_test => return,
            (Kind::Test, Gap::Harness) => format!(
                "`#[test]` fn `{name}` never runs: only targets with `harness = false` compile this file; mark it `#[trial]` \
                 (`craft_ui::testing::trial`), or remove `#[test]` and call the plain function from the target's own `main`"
            ),
            (Kind::Test, Gap::Library { .. }) => format!(
                "`#[test]` fn `{name}` never runs: only a library with `test = false` compiles this file; mark it `#[trial]` \
                 (`craft_ui::testing::trial`) under `#[cfg(feature = \"suite\")]` when the crate's test target registers the library's \
                 trials, or move it to a file of the test target"
            ),
            (Kind::Trial, Gap::Library { .. }) => format!(
                "`#[trial]` fn `{name}` never runs: only a library with `test = false` compiles this file, so `cfg(test)` is never on \
                 here; put it under `#[cfg(feature = \"suite\")]` instead, or move it to a file of the test target"
            ),
            (Kind::Test, Gap::Program) => format!(
                "`#[test]` fn `{name}` never runs: `cargo test` skips examples, benchmarks and targets with `test = false`, and no other \
                 target compiles this file; move it to a file of a test target, which can load the code it checks with `#[path]`, or set \
                 `test = true` for the target of this file when it has the standard harness"
            ),
            (Kind::Trial, Gap::Program) => format!(
                "`#[trial]` fn `{name}` never runs: `cargo test` skips examples, benchmarks and targets with `test = false`, and no other \
                 target compiles this file; move it to a file of a target whose `main` runs trials, which can load the code it checks \
                 with `#[path]`"
            ),
        };
        if self.in_macro {
            message.push_str("; `craft_ui::registry!` finds no trial that a macro writes, so write a trial outside the macro");
        }
        let (start, end) = (name.span().start(), name.span().end());
        self.findings.push(Finding::new(HARNESS, start.line, start.column + 1, end.line, message));
    }

    /// Reads the tokens of a macro, which can be a pattern such as `#[test] fn $name() {}`.
    fn tokens(&mut self, tokens: TokenStream) {
        // `kind`: an attribute before the next `fn` makes it a test. `named`: the next identifier is the name of a test.
        let (mut after_hash, mut kind, mut named) = (false, None, None);
        // A `#[cfg(test)]` counts up to the end of its item: the braces, or a semicolon.
        let outer = self.under_test;
        // Whether the next group is what a quoting macro gets.
        let mut quotes = false;
        for token in tokens {
            let hash = std::mem::replace(&mut after_hash, matches!(&token, TokenTree::Punct(p) if p.as_char() == '#'));
            let quoted = quotes && matches!(token, TokenTree::Group(_));
            quotes = match &token {
                TokenTree::Ident(name) => is_quoting(name),
                TokenTree::Punct(p) => quotes && p.as_char() == '!',
                _ => false,
            };
            match &token {
                _ if quoted => {}
                TokenTree::Group(group) if hash && group.delimiter() == Delimiter::Bracket => {
                    if let Ok(meta) = syn::parse2::<Meta>(group.stream()) {
                        kind = kind.or_else(|| kind_of(&meta));
                        self.under_test |= is_test_attr(&parse_quote!(#[#meta]));
                    }
                }
                TokenTree::Group(group) => {
                    self.tokens(group.stream());
                    if group.delimiter() == Delimiter::Brace {
                        self.under_test = outer;
                    }
                }
                TokenTree::Punct(p) if p.as_char() == ';' => self.under_test = outer,
                TokenTree::Ident(word) if *word == "fn" => named = kind.take(),
                TokenTree::Ident(name) => {
                    if let Some(kind) = named.take() {
                        self.flag(kind, name);
                    }
                }
                _ => {}
            }
        }
        self.under_test = outer;
    }
}

impl<'ast> Visit<'ast> for Tests {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = self.under_test;
        self.under_test |= item_attrs(item).iter().any(is_test_attr);
        visit::visit_item(self, item);
        self.under_test = outer;
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if let Some(kind) = f.attrs.iter().find_map(|attr| kind_of(&attr.meta)) {
            let found = self.findings.len();
            self.flag(kind, &f.sig.ident);
            if self.findings.len() > found {
                self.functions.push(function_lines(&f.attrs, &f.vis, &f.sig, f.span()));
            }
        }
        visit::visit_item_fn(self, f);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.segments.last().is_some_and(|name| is_quoting(&name.ident)) {
            return;
        }
        self.in_macro = true;
        self.macro_tokens(mac);
        self.in_macro = false;
    }
}

impl Tests {
    fn macro_tokens(&mut self, mac: &Macro) {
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

/// Whether the macro `name` makes text or tokens of what it gets, not a test.
pub(crate) fn is_quoting(name: &Ident) -> bool {
    ["stringify", "quote", "quote_spanned"].iter().any(|quoting| name == quoting)
}

/// Who gets the function of an attribute. The standard harness: `#[test]`, `#[tokio::test]`, `#[rstest]`,
/// `#[test_case(..)]`. The target's own `main`: `#[trial]`. A `cfg_attr` with one of them counts as that one.
/// `#[wasm_bindgen_test]` has a runner of its own.
fn kind_of(meta: &Meta) -> Option<Kind> {
    if let Meta::List(list) = meta
        && list.path.is_ident("cfg_attr")
    {
        let metas = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
        return metas.iter().skip(1).find_map(kind_of);
    }
    let name = &meta.path().segments.last()?.ident;
    if name == "trial" {
        return Some(Kind::Trial);
    }
    ["test", "rstest", "test_case"].iter().any(|test| name == test).then_some(Kind::Test)
}
